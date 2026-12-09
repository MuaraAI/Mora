
typedef struct {
    float val;
    int32_t grad_id;
    uint32_t grad_gen;
} MoraAgFloat;

typedef struct {
    MoraTensor t;
    int32_t grad_id;
    uint32_t grad_gen;
} MoraAgTensor;

enum {
    MORA_AG_LEAF = 0,
    MORA_AG_NEG,
    MORA_AG_SCALAR_NEG,
    MORA_AG_ELEM_BIN,
    MORA_AG_SCALAR_BIN,
    MORA_AG_SCALAR_SCALAR_BIN,
    MORA_AG_MATMUL,
    MORA_AG_RELU,
    MORA_AG_TRANSPOSE,
    MORA_AG_EXP,
    MORA_AG_LOG,
    MORA_AG_SIGMOID,
    MORA_AG_SILU,
    MORA_AG_TANH,
    MORA_AG_SOFTMAX,
    MORA_AG_SUM,
    MORA_AG_MEAN,
    MORA_AG_MSE_LOSS,
    MORA_AG_CROSS_ENTROPY,
    MORA_AG_SCALAR_SQRT,
    MORA_AG_L2_NORM_SCALAR,
    MORA_AG_L2_NORM_ROWS,
    MORA_AG_RMSNORM,
    MORA_AG_EMBED,
    MORA_AG_CAUSAL_ATTENTION,
    MORA_AG_CONCAT,
    MORA_AG_RESHAPE
};

typedef struct {
    int op;
    int sub_op;
    bool is_scalar;
    bool scalar_left;
    bool has_grad_tensor;
    int32_t a;
    int32_t b;
    int32_t c;
    float grad_scalar;
    float *grad_tensor;
    MoraTensor a_val;
    MoraTensor b_val;
    MoraTensor c_val;
    MoraTensor out_val;
    float a_scalar;
    float b_scalar;
    size_t extra_idx;
    size_t rank;
    int64_t dims[8];
    size_t len;
} MoraAgNode;

typedef struct {
    uint32_t gen;
    MoraAgNode *nodes;
    size_t len;
    size_t cap;
    MoraArena arena;
    MoraMark start_mark;
    bool initialized;
} MoraAgTape;

static MoraAgTape g_mora_ag = { 1u, NULL, 0u, 0u, {NULL, 0u, 0u, 0u}, {0u, 0u}, false };

static void mora_ag_ensure_init(void) {
    if (!g_mora_ag.initialized) {
        g_mora_ag.gen = 1u;
        g_mora_ag.start_mark = mora_arena_mark(&g_mora_ag.arena);
        g_mora_ag.initialized = true;
    }
}

static void mora_ag_reset(void) {
    mora_ag_ensure_init();
    mora_arena_reset(&g_mora_ag.arena, g_mora_ag.start_mark);
    g_mora_ag.len = 0u;
    g_mora_ag.gen += 1u;
    if (g_mora_ag.gen == 0u) g_mora_ag.gen = 1u;
}

static void mora_ag_free(void) {
    free(g_mora_ag.nodes);
    g_mora_ag.nodes = NULL;
    g_mora_ag.len = 0u;
    g_mora_ag.cap = 0u;
    for (size_t i = 0; i < g_mora_ag.arena.num_slabs; i++) {
        free(g_mora_ag.arena.slabs[i].buf);
    }
    free(g_mora_ag.arena.slabs);
    g_mora_ag.arena.slabs = NULL;
    g_mora_ag.arena.num_slabs = 0u;
    g_mora_ag.arena.cap_slabs = 0u;
    g_mora_ag.arena.cur_slab = 0u;
    g_mora_ag.initialized = false;
}

static MoraAgFloat mora_ag_float(float v) {
    MoraAgFloat r = { v, -1, 0u };
    return r;
}

static MoraAgTensor mora_ag_wrap(MoraTensor t) {
    MoraAgTensor r = { t, -1, 0u };
    return r;
}

static int32_t mora_ag_active_id(int32_t id, uint32_t gen) {
    mora_ag_ensure_init();
    if (id >= 0 && gen == g_mora_ag.gen && (size_t)id < g_mora_ag.len) {
        return id;
    }
    return -1;
}

static int32_t mora_ag_push_node(MoraAgNode n) {
    mora_ag_ensure_init();
    if (g_mora_ag.len == g_mora_ag.cap) {
        size_t ncap = g_mora_ag.cap == 0u ? 64u : g_mora_ag.cap * 2u;
        MoraAgNode *nn = (MoraAgNode *)realloc(g_mora_ag.nodes, ncap * sizeof(MoraAgNode));
        if (!nn) { fprintf(stderr, "mora native OOM (autograd tape)\n"); exit(1); }
        g_mora_ag.nodes = nn;
        g_mora_ag.cap = ncap;
    }
    int32_t id = (int32_t)g_mora_ag.len;
    g_mora_ag.nodes[g_mora_ag.len++] = n;
    return id;
}

static MoraTensor mora_ag_copy_tensor(MoraTensor src) {
    MoraTensor c = mora_tensor_alloc(&g_mora_ag.arena, src.rank, src.dims);
    if (src.len > 0u) memcpy(c.data, src.data, src.len * sizeof(float));
    return c;
}

static MoraAgNode mora_ag_make_node(int op, bool is_scalar, size_t rank, const int64_t *dims, size_t len) {
    MoraAgNode n;
    memset(&n, 0, sizeof(n));
    n.op = op;
    n.is_scalar = is_scalar;
    n.a = -1;
    n.b = -1;
    n.c = -1;
    n.rank = rank;
    n.len = len;
    if (dims) {
        for (size_t i = 0; i < rank && i < 8u; i++) n.dims[i] = dims[i];
    }
    return n;
}

static void mora_ag_accum_scalar(int32_t nid, float g) {
    if (nid < 0 || (size_t)nid >= g_mora_ag.len) return;
    g_mora_ag.nodes[nid].grad_scalar += g;
}

static void mora_ag_accum_tensor(int32_t nid, const float *g, size_t n) {
    if (nid < 0 || (size_t)nid >= g_mora_ag.len) return;
    MoraAgNode *node = &g_mora_ag.nodes[nid];
    if (!node->has_grad_tensor) {
        node->grad_tensor = (float *)mora_arena_alloc(&g_mora_ag.arena, node->len * sizeof(float));
        if (node->len > 0u) memset(node->grad_tensor, 0, node->len * sizeof(float));
        node->has_grad_tensor = true;
    }
    size_t count = n < node->len ? n : node->len;
    for (size_t i = 0; i < count; i++) node->grad_tensor[i] += g[i];
}

static MoraAgTensor mora_ag_track(MoraAgTensor t) {
    mora_ag_ensure_init();
    MoraAgNode n = mora_ag_make_node(MORA_AG_LEAF, false, t.t.rank, t.t.dims, t.t.len);
    int32_t id = mora_ag_push_node(n);
    MoraAgTensor out = t;
    out.grad_id = id;
    out.grad_gen = g_mora_ag.gen;
    return out;
}

static MoraAgTensor mora_ag_detach(MoraAgTensor t) {
    t.grad_id = -1;
    t.grad_gen = 0u;
    return t;
}

static MoraAgTensor mora_ag_tensor_promote(MoraArena *caller, MoraAgTensor src) {
    MoraAgTensor out;
    out.t = mora_tensor_promote(caller, src.t);
    out.grad_id = src.grad_id;
    out.grad_gen = src.grad_gen;
    return out;
}

static MoraAgTensor mora_ag_grad(MoraArena *a, MoraAgTensor src) {
    int32_t nid = mora_ag_active_id(src.grad_id, src.grad_gen);
    if (nid < 0) {
        fprintf(stderr, "error[E0407]: tensor belum ditrack dengan autograd.track(...); tidak memiliki gradien\n");
        exit(1);
    }
    MoraAgNode *node = &g_mora_ag.nodes[nid];
    if (node->is_scalar) {
        fprintf(stderr, "error[E0407]: node autograd bukan tensor\n");
        exit(1);
    }
    MoraTensor out = mora_zeros(a, src.t.rank, src.t.dims);
    if (node->has_grad_tensor && node->grad_tensor && out.len > 0u) {
        size_t n = out.len < node->len ? out.len : node->len;
        memcpy(out.data, node->grad_tensor, n * sizeof(float));
    }
    return mora_ag_wrap(out);
}

static void mora_ag_backward(MoraAgFloat loss) {
    int32_t root = mora_ag_active_id(loss.grad_id, loss.grad_gen);
    if (root < 0 || !g_mora_ag.nodes[root].is_scalar) {
        fprintf(stderr, "error[E0407]: nilai loss tidak terhubung ke graf autograd (gunakan autograd.track pada parameter)\n");
        exit(1);
    }
    g_mora_ag.nodes[root].grad_scalar += 1.0f;

    MoraMark bw_mark = mora_arena_mark(&g_mora_ag.arena);
    for (size_t k = (size_t)root + 1u; k > 0u; k--) {
        size_t idx = k - 1u;
        MoraAgNode node = g_mora_ag.nodes[idx];
        if (node.is_scalar) {
            float g = node.grad_scalar;
            if (g == 0.0f) continue;
            switch (node.op) {
                case MORA_AG_LEAF: break;
                case MORA_AG_SCALAR_NEG:
                    mora_ag_accum_scalar(node.a, -g);
                    break;
                case MORA_AG_SCALAR_SQRT:
                    if (node.a_scalar > 1e-12f) {
                        mora_ag_accum_scalar(node.a, g * 0.5f / node.a_scalar);
                    }
                    break;
                case MORA_AG_L2_NORM_SCALAR:
                    if (node.a >= 0 && node.a_scalar > 1e-12f) {
                        size_t n = node.a_val.len;
                        float inv = g / node.a_scalar;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = node.a_val.data[i] * inv;
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    break;
                case MORA_AG_SCALAR_SCALAR_BIN:
                    if (node.sub_op == 0) {
                        mora_ag_accum_scalar(node.a, g);
                        mora_ag_accum_scalar(node.b, g);
                    } else if (node.sub_op == 1) {
                        mora_ag_accum_scalar(node.a, g);
                        mora_ag_accum_scalar(node.b, -g);
                    } else if (node.sub_op == 2) {
                        mora_ag_accum_scalar(node.a, g * node.b_scalar);
                        mora_ag_accum_scalar(node.b, g * node.a_scalar);
                    } else {
                        mora_ag_accum_scalar(node.a, g / node.b_scalar);
                        mora_ag_accum_scalar(node.b, -g * node.a_scalar / (node.b_scalar * node.b_scalar));
                    }
                    break;
                case MORA_AG_MATMUL: {
                    size_t n = node.a_val.len;
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = g * node.b_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    if (node.b >= 0) {
                        float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) gb[i] = g * node.a_val.data[i];
                        mora_ag_accum_tensor(node.b, gb, n);
                    }
                    break;
                }
                case MORA_AG_SUM:
                    if (node.a >= 0) {
                        size_t n = node.len;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = g;
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    break;
                case MORA_AG_MEAN:
                    if (node.a >= 0) {
                        size_t n = node.len;
                        float sc = n > 0u ? g / (float)n : 0.0f;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) ga[i] = sc;
                        mora_ag_accum_tensor(node.a, ga, n);
                    }
                    break;
                case MORA_AG_MSE_LOSS: {
                    size_t n = node.a_val.len;
                    float sc = n > 0u ? (g * 2.0f / (float)n) : 0.0f;
                    if (node.a >= 0 || node.b >= 0) {
                        float *diff = (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float));
                        for (size_t i = 0; i < n; i++) {
                            diff[i] = sc * (node.a_val.data[i] - node.b_val.data[i]);
                        }
                        if (node.a >= 0) mora_ag_accum_tensor(node.a, diff, n);
                        if (node.b >= 0) {
                            for (size_t i = 0; i < n; i++) diff[i] = -diff[i];
                            mora_ag_accum_tensor(node.b, diff, n);
                        }
                    }
                    break;
                }
                case MORA_AG_CROSS_ENTROPY: {
                    size_t rows = (size_t)node.out_val.dims[0];
                    size_t cols = (size_t)node.out_val.dims[1];
                    float inv_b = rows > 0u ? g / (float)rows : 0.0f;
                    if (node.a >= 0) {
                        float *gl = (float *)mora_arena_alloc(&g_mora_ag.arena, rows * cols * sizeof(float));
                        for (size_t r = 0; r < rows; r++) {
                            size_t off = r * cols;
                            float rsum = 0.0f;
                            for (size_t c = 0; c < cols; c++) rsum += node.b_val.data[off + c];
                            for (size_t c = 0; c < cols; c++) {
                                float p = node.out_val.data[off + c];
                                float t = node.b_val.data[off + c];
                                gl[off + c] = inv_b * (rsum * p - t);
                            }
                        }
                        mora_ag_accum_tensor(node.a, gl, rows * cols);
                    }
                    if (node.b >= 0) {
                        float *gt = (float *)mora_arena_alloc(&g_mora_ag.arena, rows * cols * sizeof(float));
                        for (size_t i = 0; i < rows * cols; i++) gt[i] = -inv_b * node.a_val.data[i];
                        mora_ag_accum_tensor(node.b, gt, rows * cols);
                    }
                    break;
                }
                default: break;
            }
        } else {
            if (!node.has_grad_tensor || !node.grad_tensor) continue;
            const float *gout = node.grad_tensor;
            size_t out_len = node.len;
            switch (node.op) {
                case MORA_AG_LEAF: break;
                case MORA_AG_NEG:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = -gout[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_ELEM_BIN: {
                    size_t max_rank = node.rank;
                    size_t ls[8], rs[8], coords[8];
                    mora_compute_bcast_strides(node.a_val.dims, node.a_val.rank, max_rank, ls);
                    mora_compute_bcast_strides(node.b_val.dims, node.b_val.rank, max_rank, rs);
                    memset(coords, 0, sizeof(coords));
                    float *ga = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.a_val.len * sizeof(float)) : NULL;
                    float *gb = node.b >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.b_val.len * sizeof(float)) : NULL;
                    if (ga && node.a_val.len > 0u) memset(ga, 0, node.a_val.len * sizeof(float));
                    if (gb && node.b_val.len > 0u) memset(gb, 0, node.b_val.len * sizeof(float));
                    for (size_t i = 0; i < out_len; i++) {
                        float g = gout[i];
                        size_t lo = 0u, ro = 0u;
                        for (size_t ax = 0; ax < max_rank; ax++) {
                            lo += coords[ax] * ls[ax];
                            ro += coords[ax] * rs[ax];
                        }
                        float av = node.a_val.data[lo];
                        float bv = node.b_val.data[ro];
                        if (node.sub_op == 0) {
                            if (ga) ga[lo] += g;
                            if (gb) gb[ro] += g;
                        } else if (node.sub_op == 1) {
                            if (ga) ga[lo] += g;
                            if (gb) gb[ro] -= g;
                        } else if (node.sub_op == 2) {
                            if (ga) ga[lo] += g * bv;
                            if (gb) gb[ro] += g * av;
                        } else {
                            if (ga) ga[lo] += g / bv;
                            if (gb) gb[ro] -= g * av / (bv * bv);
                        }
                        for (size_t ax = max_rank; ax > 0u; ax--) {
                            size_t a = ax - 1u;
                            coords[a]++;
                            if (coords[a] < (size_t)node.dims[a]) break;
                            coords[a] = 0u;
                        }
                    }
                    if (ga) mora_ag_accum_tensor(node.a, ga, node.a_val.len);
                    if (gb) mora_ag_accum_tensor(node.b, gb, node.b_val.len);
                    break;
                }
                case MORA_AG_SCALAR_BIN: {
                    size_t n = node.a_val.len;
                    float *gt = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, n * sizeof(float)) : NULL;
                    float gs = 0.0f;
                    float sv = node.a_scalar;
                    for (size_t i = 0; i < n; i++) {
                        float g = gout[i];
                        float tv = node.a_val.data[i];
                        if (node.sub_op == 0) {
                            if (gt) gt[i] = g;
                            gs += g;
                        } else if (node.sub_op == 1) {
                            if (node.scalar_left) {
                                gs += g;
                                if (gt) gt[i] = -g;
                            } else {
                                if (gt) gt[i] = g;
                                gs -= g;
                            }
                        } else if (node.sub_op == 2) {
                            if (gt) gt[i] = g * sv;
                            gs += g * tv;
                        } else {
                            if (node.scalar_left) {
                                gs += g / tv;
                                if (gt) gt[i] = -g * sv / (tv * tv);
                            } else {
                                if (gt) gt[i] = g / sv;
                                gs -= g * tv / (sv * sv);
                            }
                        }
                    }
                    if (gt) mora_ag_accum_tensor(node.a, gt, n);
                    if (node.b >= 0) mora_ag_accum_scalar(node.b, gs);
                    break;
                }
                case MORA_AG_MATMUL: {
                    if (node.a_val.rank == 2u && node.b_val.rank == 2u) {
                        size_t m = (size_t)node.a_val.dims[0], k_d = (size_t)node.a_val.dims[1], n = (size_t)node.b_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, m * k_d * sizeof(float));
                            memset(ga, 0, m * k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                for (size_t j = 0; j < n; j++) {
                                    float gij = gout[i * n + j];
                                    for (size_t p = 0; p < k_d; p++) {
                                        ga[i * k_d + p] += gij * node.b_val.data[p * n + j];
                                    }
                                }
                            }
                            mora_ag_accum_tensor(node.a, ga, m * k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * n * sizeof(float));
                            memset(gb, 0, k_d * n * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                for (size_t p = 0; p < k_d; p++) {
                                    float aip = node.a_val.data[i * k_d + p];
                                    for (size_t j = 0; j < n; j++) {
                                        gb[p * n + j] += aip * gout[i * n + j];
                                    }
                                }
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d * n);
                        }
                    } else if (node.a_val.rank == 2u && node.b_val.rank == 1u) {
                        size_t m = (size_t)node.a_val.dims[0], k_d = (size_t)node.a_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, m * k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                float gi = gout[i];
                                for (size_t p = 0; p < k_d; p++) ga[i * k_d + p] = gi * node.b_val.data[p];
                            }
                            mora_ag_accum_tensor(node.a, ga, m * k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * sizeof(float));
                            memset(gb, 0, k_d * sizeof(float));
                            for (size_t i = 0; i < m; i++) {
                                float gi = gout[i];
                                for (size_t p = 0; p < k_d; p++) gb[p] += node.a_val.data[i * k_d + p] * gi;
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d);
                        }
                    } else if (node.a_val.rank == 1u && node.b_val.rank == 2u) {
                        size_t k_d = (size_t)node.a_val.dims[0], n = (size_t)node.b_val.dims[1];
                        if (node.a >= 0) {
                            float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * sizeof(float));
                            for (size_t p = 0; p < k_d; p++) {
                                float acc = 0.0f;
                                for (size_t j = 0; j < n; j++) acc += node.b_val.data[p * n + j] * gout[j];
                                ga[p] = acc;
                            }
                            mora_ag_accum_tensor(node.a, ga, k_d);
                        }
                        if (node.b >= 0) {
                            float *gb = (float *)mora_arena_alloc(&g_mora_ag.arena, k_d * n * sizeof(float));
                            for (size_t p = 0; p < k_d; p++) {
                                float ap = node.a_val.data[p];
                                for (size_t j = 0; j < n; j++) gb[p * n + j] = ap * gout[j];
                            }
                            mora_ag_accum_tensor(node.b, gb, k_d * n);
                        }
                    }
                    break;
                }
                case MORA_AG_RELU:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = node.a_val.data[i] > 0.0f ? gout[i] : 0.0f;
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_TRANSPOSE:
                    if (node.a >= 0 && node.rank == 2u) {
                        size_t r_o = (size_t)node.dims[0], c_o = (size_t)node.dims[1];
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, r_o * c_o * sizeof(float));
                        for (size_t r = 0; r < r_o; r++) {
                            for (size_t c = 0; c < c_o; c++) ga[c * r_o + r] = gout[r * c_o + c];
                        }
                        mora_ag_accum_tensor(node.a, ga, r_o * c_o);
                    }
                    break;
                case MORA_AG_EXP:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = gout[i] * node.out_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_LOG:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) ga[i] = gout[i] / node.a_val.data[i];
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SIGMOID:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float y = node.out_val.data[i];
                            ga[i] = gout[i] * y * (1.0f - y);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SILU:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float x = node.a_val.data[i];
                            float s = x >= 0.0f ? (1.0f / (1.0f + expf(-x))) : (expf(x) / (1.0f + expf(x)));
                            ga[i] = gout[i] * s * (1.0f + x * (1.0f - s));
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_TANH:
                    if (node.a >= 0) {
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t i = 0; i < out_len; i++) {
                            float y = node.out_val.data[i];
                            ga[i] = gout[i] * (1.0f - y * y);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_SOFTMAX:
                    if (node.a >= 0) {
                        size_t cols = node.rank > 0u ? (size_t)node.dims[node.rank - 1u] : 0u;
                        size_t rows = cols > 0u ? out_len / cols : 0u;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, out_len * sizeof(float));
                        for (size_t r = 0; r < rows; r++) {
                            size_t off = r * cols;
                            float dot = 0.0f;
                            for (size_t c = 0; c < cols; c++) dot += gout[off + c] * node.out_val.data[off + c];
                            for (size_t c = 0; c < cols; c++) ga[off + c] = node.out_val.data[off + c] * (gout[off + c] - dot);
                        }
                        mora_ag_accum_tensor(node.a, ga, out_len);
                    }
                    break;
                case MORA_AG_L2_NORM_ROWS:
                    if (node.a >= 0) {
                        size_t rows = node.out_val.len;
                        size_t cols = rows > 0u ? node.a_val.len / rows : 0u;
                        float *ga = (float *)mora_arena_alloc(&g_mora_ag.arena, node.a_val.len * sizeof(float));
                        memset(ga, 0, node.a_val.len * sizeof(float));
                        for (size_t r = 0; r < rows; r++) {
                            float norm = node.out_val.data[r];
                            if (norm > 1e-12f) {
                                float sc = gout[r] / norm;
                                size_t off = r * cols;
                                for (size_t c = 0; c < cols; c++) ga[off + c] = node.a_val.data[off + c] * sc;
                            }
                        }
                        mora_ag_accum_tensor(node.a, ga, node.a_val.len);
                    }
                    break;
                case MORA_AG_RMSNORM: {
                    size_t cols = node.b_val.len;
                    size_t rows = cols > 0u ? node.a_val.len / cols : 0u;
                    float *gx = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.a_val.len * sizeof(float)) : NULL;
                    float *gw = node.b >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, cols * sizeof(float)) : NULL;
                    if (gw) memset(gw, 0, cols * sizeof(float));
                    for (size_t r = 0; r < rows; r++) {
                        size_t off = r * cols;
                        const float *xr = node.a_val.data + off;
                        const float *dy = gout + off;
                        float sq_sum = 0.0f;
                        for (size_t c = 0; c < cols; c++) sq_sum += xr[c] * xr[c];
                        float inv = 1.0f / sqrtf(sq_sum / (float)cols + node.a_scalar);
                        float mean_mx = 0.0f;
                        for (size_t c = 0; c < cols; c++) {
                            float x_hat = xr[c] * inv;
                            if (gw) gw[c] += dy[c] * x_hat;
                            mean_mx += dy[c] * node.b_val.data[c] * x_hat;
                        }
                        mean_mx /= (float)cols;
                        if (gx) {
                            for (size_t c = 0; c < cols; c++) {
                                float x_hat = xr[c] * inv;
                                gx[off + c] = inv * (dy[c] * node.b_val.data[c] - x_hat * mean_mx);
                            }
                        }
                    }
                    if (gx) mora_ag_accum_tensor(node.a, gx, node.a_val.len);
                    if (gw) mora_ag_accum_tensor(node.b, gw, cols);
                    break;
                }
                case MORA_AG_EMBED:
                    if (node.a >= 0) {
                        size_t vocab = (size_t)node.dims[0];
                        size_t dim = (size_t)node.dims[1];
                        size_t id = node.extra_idx;
                        if (id < vocab) {
                            float *gt = (float *)mora_arena_alloc(&g_mora_ag.arena, vocab * dim * sizeof(float));
                            memset(gt, 0, vocab * dim * sizeof(float));
                            size_t n = dim < out_len ? dim : out_len;
                            memcpy(gt + id * dim, gout, n * sizeof(float));
                            mora_ag_accum_tensor(node.a, gt, vocab * dim);
                        }
                    }
                    break;
                case MORA_AG_CAUSAL_ATTENTION: {
                    size_t seq = (size_t)node.a_val.dims[0];
                    size_t dim = (size_t)node.a_val.dims[1];
                    float scale = 1.0f / sqrtf((float)dim);
                    float *dq = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, seq * dim * sizeof(float)) : NULL;
                    float *dk = node.b >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, seq * dim * sizeof(float)) : NULL;
                    float *dv = node.c >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, seq * dim * sizeof(float)) : NULL;
                    if (dq) memset(dq, 0, seq * dim * sizeof(float));
                    if (dk) memset(dk, 0, seq * dim * sizeof(float));
                    if (dv) memset(dv, 0, seq * dim * sizeof(float));
                    float *probs = (float *)mora_arena_alloc(&g_mora_ag.arena, seq * sizeof(float));
                    float *dp = (float *)mora_arena_alloc(&g_mora_ag.arena, seq * sizeof(float));
                    for (size_t i = 0; i < seq; i++) {
                        const float *qr = node.a_val.data + i * dim;
                        const float *dor = gout + i * dim;
                        float max_s = -INFINITY;
                        for (size_t j = 0; j <= i; j++) {
                            const float *kr = node.b_val.data + j * dim;
                            float dot = 0.0f;
                            for (size_t c = 0; c < dim; c++) dot += qr[c] * kr[c];
                            float sc = dot * scale;
                            probs[j] = sc;
                            if (sc > max_s) max_s = sc;
                        }
                        float sum_e = 0.0f;
                        for (size_t j = 0; j <= i; j++) {
                            float e = expf(probs[j] - max_s);
                            probs[j] = e;
                            sum_e += e;
                        }
                        float inv = 1.0f / sum_e;
                        float dot_p = 0.0f;
                        for (size_t j = 0; j <= i; j++) {
                            float pij = probs[j] * inv;
                            probs[j] = pij;
                            const float *vr = node.c_val.data + j * dim;
                            if (dv) {
                                float *dvr = dv + j * dim;
                                for (size_t c = 0; c < dim; c++) dvr[c] += pij * dor[c];
                            }
                            float dpj = 0.0f;
                            for (size_t c = 0; c < dim; c++) dpj += dor[c] * vr[c];
                            dp[j] = dpj;
                            dot_p += pij * dpj;
                        }
                        if (dq || dk) {
                            for (size_t j = 0; j <= i; j++) {
                                float ds = probs[j] * (dp[j] - dot_p) * scale;
                                const float *kr = node.b_val.data + j * dim;
                                if (dq) {
                                    float *dqr = dq + i * dim;
                                    for (size_t c = 0; c < dim; c++) dqr[c] += ds * kr[c];
                                }
                                if (dk) {
                                    float *dkr = dk + j * dim;
                                    for (size_t c = 0; c < dim; c++) dkr[c] += ds * qr[c];
                                }
                            }
                        }
                    }
                    if (dq) mora_ag_accum_tensor(node.a, dq, seq * dim);
                    if (dk) mora_ag_accum_tensor(node.b, dk, seq * dim);
                    if (dv) mora_ag_accum_tensor(node.c, dv, seq * dim);
                    break;
                }
                case MORA_AG_CONCAT: {
                    size_t ax = node.extra_idx;
                    size_t outer = 1u, inner = 1u;
                    for (size_t i = 0; i < ax; i++) outer *= (size_t)node.dims[i];
                    for (size_t i = ax + 1u; i < node.rank; i++) inner *= (size_t)node.dims[i];
                    size_t a_dim = (size_t)node.a_val.dims[ax];
                    size_t b_dim = (size_t)node.b_val.dims[ax];
                    size_t out_dim = a_dim + b_dim;
                    float *ga = node.a >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.a_val.len * sizeof(float)) : NULL;
                    float *gb = node.b >= 0 ? (float *)mora_arena_alloc(&g_mora_ag.arena, node.b_val.len * sizeof(float)) : NULL;
                    size_t oa = 0u, ob = 0u;
                    for (size_t o = 0; o < outer; o++) {
                        size_t base = o * out_dim * inner;
                        if (ga && a_dim * inner > 0u) {
                            memcpy(ga + oa, gout + base, a_dim * inner * sizeof(float));
                            oa += a_dim * inner;
                        }
                        if (gb && b_dim * inner > 0u) {
                            memcpy(gb + ob, gout + base + a_dim * inner, b_dim * inner * sizeof(float));
                            ob += b_dim * inner;
                        }
                    }
                    if (ga) mora_ag_accum_tensor(node.a, ga, node.a_val.len);
                    if (gb) mora_ag_accum_tensor(node.b, gb, node.b_val.len);
                    break;
                }
                case MORA_AG_RESHAPE:
                    if (node.a >= 0) {
                        mora_ag_accum_tensor(node.a, gout, out_len);
                    }
                    break;
                default: break;
            }
        }
    }
    (void)bw_mark;
}

static MoraAgFloat mora_ag_scalar_neg(MoraAgFloat x) {
    int32_t na = mora_ag_active_id(x.grad_id, x.grad_gen);
    MoraAgFloat out = mora_ag_float(-x.val);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_NEG, true, 0u, NULL, 0u);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_scalar_scalar_op(MoraAgFloat a, MoraAgFloat b, int op) {
    float v = op == 0 ? (a.val + b.val) : op == 1 ? (a.val - b.val) : op == 2 ? (a.val * b.val) : (a.val / b.val);
    int32_t na = mora_ag_active_id(a.grad_id, a.grad_gen);
    int32_t nb = mora_ag_active_id(b.grad_id, b.grad_gen);
    MoraAgFloat out = mora_ag_float(v);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_SCALAR_BIN, true, 0u, NULL, 0u);
        n.sub_op = op;
        n.a = na;
        n.b = nb;
        n.a_scalar = a.val;
        n.b_scalar = b.val;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_neg(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_neg(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_NEG, false, t.rank, t.dims, t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_broadcast_op(MoraArena *a, MoraAgTensor lhs, MoraAgTensor rhs, int op) {
    MoraTensor t = mora_broadcast_op(a, lhs.t, rhs.t, op);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_ELEM_BIN, false, t.rank, t.dims, t.len);
        n.sub_op = op;
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_scalar_op(MoraArena *a, MoraAgTensor t, MoraAgFloat s, bool scalar_left, int op) {
    MoraTensor res = mora_scalar_op(a, t.t, s.val, scalar_left, op);
    int32_t nt = mora_ag_active_id(t.grad_id, t.grad_gen);
    int32_t ns = mora_ag_active_id(s.grad_id, s.grad_gen);
    MoraAgTensor out = mora_ag_wrap(res);
    if (nt >= 0 || ns >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_BIN, false, res.rank, res.dims, res.len);
        n.sub_op = op;
        n.scalar_left = scalar_left;
        n.a = nt;
        n.b = ns;
        n.a_val = mora_ag_copy_tensor(t.t);
        n.a_scalar = s.val;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_matmul_tensor(MoraArena *a, MoraAgTensor lhs, MoraAgTensor rhs) {
    MoraTensor t = mora_matmul_tensor(a, lhs.t, rhs.t);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MATMUL, false, t.rank, t.dims, t.len);
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_matmul_scalar(MoraAgTensor lhs, MoraAgTensor rhs) {
    float f = mora_matmul_scalar(lhs.t, rhs.t);
    int32_t na = mora_ag_active_id(lhs.grad_id, lhs.grad_gen);
    int32_t nb = mora_ag_active_id(rhs.grad_id, rhs.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MATMUL, true, 0u, NULL, 0u);
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(lhs.t);
        n.b_val = mora_ag_copy_tensor(rhs.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_relu(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_relu(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_RELU, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_transpose(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_transpose(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_TRANSPOSE, false, t.rank, t.dims, t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_exp(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_exp(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_EXP, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_log(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_log(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_LOG, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_sigmoid(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_sigmoid(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SIGMOID, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_tanh(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_tanh(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_TANH, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_softmax(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_softmax(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SOFTMAX, false, t.rank, t.dims, t.len);
        n.a = na;
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_silu(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_silu(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SILU, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_sum(MoraAgTensor src) {
    float f = mora_tensor_sum(src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SUM, true, src.t.rank, src.t.dims, src.t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_mean(MoraAgTensor src) {
    float f = mora_tensor_mean(src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MEAN, true, src.t.rank, src.t.dims, src.t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_mse_loss(MoraAgTensor pred, MoraAgTensor target) {
    float f = mora_tensor_mse_loss(pred.t, target.t);
    int32_t np = mora_ag_active_id(pred.grad_id, pred.grad_gen);
    int32_t nt = mora_ag_active_id(target.grad_id, target.grad_gen);
    MoraAgFloat out = mora_ag_float(f);
    if (np >= 0 || nt >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_MSE_LOSS, true, 0u, NULL, 0u);
        n.a = np;
        n.b = nt;
        n.a_val = mora_ag_copy_tensor(pred.t);
        n.b_val = mora_ag_copy_tensor(target.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgFloat mora_ag_cross_entropy(MoraAgTensor logits, MoraAgTensor targets) {
    int32_t nl = mora_ag_active_id(logits.grad_id, logits.grad_gen);
    int32_t nt = mora_ag_active_id(targets.grad_id, targets.grad_gen);
    if (nl < 0 && nt < 0) {
        return mora_ag_float(mora_tensor_cross_entropy(logits.t, targets.t));
    }
    if (logits.t.rank != 2u || targets.t.rank != 2u ||
        logits.t.dims[0] != targets.t.dims[0] || logits.t.dims[1] != targets.t.dims[1]) {
        fprintf(stderr, "error[E0402]: cross_entropy mengharapkan shape logits dan targets 2D yang sama\n");
        exit(1);
    }
    size_t rows = (size_t)logits.t.dims[0], cols = (size_t)logits.t.dims[1];
    if (rows == 0u || cols == 0u) {
        fprintf(stderr, "error[E0401]: cross_entropy dipanggil pada tensor kosong\n");
        exit(1);
    }
    MoraTensor probs = mora_tensor_alloc(&g_mora_ag.arena, 2u, logits.t.dims);
    MoraTensor log_probs = mora_tensor_alloc(&g_mora_ag.arena, 2u, logits.t.dims);
    float total_loss = 0.0f;
    for (size_t r = 0; r < rows; r++) {
        size_t off = r * cols;
        float max_v = logits.t.data[off];
        for (size_t c = 1; c < cols; c++) {
            if (logits.t.data[off + c] > max_v) max_v = logits.t.data[off + c];
        }
        float sum_e = 0.0f;
        for (size_t c = 0; c < cols; c++) {
            float e = expf(logits.t.data[off + c] - max_v);
            probs.data[off + c] = e;
            sum_e += e;
        }
        float inv_s = 1.0f / sum_e;
        float log_z = max_v + logf(sum_e);
        for (size_t c = 0; c < cols; c++) {
            probs.data[off + c] *= inv_s;
            float lp = logits.t.data[off + c] - log_z;
            log_probs.data[off + c] = lp;
            total_loss -= targets.t.data[off + c] * lp;
        }
    }
    MoraAgNode n = mora_ag_make_node(MORA_AG_CROSS_ENTROPY, true, 0u, NULL, 0u);
    n.a = nl;
    n.b = nt;
    n.out_val = probs;
    n.a_val = log_probs;
    n.b_val = mora_ag_copy_tensor(targets.t);
    MoraAgFloat out = mora_ag_float(total_loss / (float)rows);
    out.grad_id = mora_ag_push_node(n);
    out.grad_gen = g_mora_ag.gen;
    return out;
}

static MoraAgFloat mora_ag_sqrt(MoraAgFloat x) {
    float v = sqrtf(x.val);
    int32_t na = mora_ag_active_id(x.grad_id, x.grad_gen);
    MoraAgFloat out = mora_ag_float(v);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_SCALAR_SQRT, true, 0u, NULL, 0u);
        n.a = na;
        n.a_scalar = v;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static float mora_tensor_l2_norm_scalar(MoraTensor t);
static MoraTensor mora_tensor_l2_norm_rows(MoraArena *a, MoraTensor t);

static MoraAgFloat mora_ag_l2_norm_scalar(MoraAgTensor src) {
    float v = mora_tensor_l2_norm_scalar(src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgFloat out = mora_ag_float(v);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_L2_NORM_SCALAR, true, 0u, NULL, 0u);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        n.a_scalar = v;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_l2_norm_rows(MoraArena *a, MoraAgTensor src) {
    MoraTensor t = mora_tensor_l2_norm_rows(a, src.t);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_L2_NORM_ROWS, false, t.rank, t.dims, t.len);
        n.a = na;
        n.a_val = mora_ag_copy_tensor(src.t);
        n.out_val = mora_ag_copy_tensor(t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_rmsnorm(MoraArena *a, MoraAgTensor x, MoraAgTensor w, float eps) {
    MoraTensor t = mora_tensor_rmsnorm(a, x.t, w.t, eps);
    int32_t nx = mora_ag_active_id(x.grad_id, x.grad_gen);
    int32_t nw = mora_ag_active_id(w.grad_id, w.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (nx >= 0 || nw >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_RMSNORM, false, t.rank, t.dims, t.len);
        n.a = nx;
        n.b = nw;
        n.a_val = mora_ag_copy_tensor(x.t);
        n.b_val = mora_ag_copy_tensor(w.t);
        n.a_scalar = eps;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_embed(MoraArena *a, MoraAgTensor tbl, int64_t id) {
    MoraTensor t = mora_tensor_embed(a, tbl.t, id);
    int32_t nt = mora_ag_active_id(tbl.grad_id, tbl.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (nt >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_EMBED, false, tbl.t.rank, tbl.t.dims, t.len);
        n.a = nt;
        n.extra_idx = (size_t)id;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_causal_attention(MoraArena *a, MoraAgTensor q, MoraAgTensor k, MoraAgTensor v) {
    MoraTensor t = mora_tensor_causal_attention(a, q.t, k.t, v.t);
    int32_t nq = mora_ag_active_id(q.grad_id, q.grad_gen);
    int32_t nk = mora_ag_active_id(k.grad_id, k.grad_gen);
    int32_t nv = mora_ag_active_id(v.grad_id, v.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (nq >= 0 || nk >= 0 || nv >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_CAUSAL_ATTENTION, false, t.rank, t.dims, t.len);
        n.a = nq;
        n.b = nk;
        n.c = nv;
        n.a_val = mora_ag_copy_tensor(q.t);
        n.b_val = mora_ag_copy_tensor(k.t);
        n.c_val = mora_ag_copy_tensor(v.t);
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_concat(MoraArena *a, MoraAgTensor ta, MoraAgTensor tb, int64_t axis) {
    MoraTensor t = mora_tensor_concat(a, ta.t, tb.t, axis);
    int32_t na = mora_ag_active_id(ta.grad_id, ta.grad_gen);
    int32_t nb = mora_ag_active_id(tb.grad_id, tb.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0 || nb >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_CONCAT, false, t.rank, t.dims, t.len);
        n.a = na;
        n.b = nb;
        n.a_val = mora_ag_copy_tensor(ta.t);
        n.b_val = mora_ag_copy_tensor(tb.t);
        n.extra_idx = (size_t)axis;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

static MoraAgTensor mora_ag_reshape(MoraArena *a, MoraAgTensor src, size_t ndims, const int64_t *dims) {
    MoraTensor t = mora_tensor_reshape(a, src.t, ndims, dims);
    int32_t na = mora_ag_active_id(src.grad_id, src.grad_gen);
    MoraAgTensor out = mora_ag_wrap(t);
    if (na >= 0) {
        MoraAgNode n = mora_ag_make_node(MORA_AG_RESHAPE, false, t.rank, t.dims, t.len);
        n.a = na;
        out.grad_id = mora_ag_push_node(n);
        out.grad_gen = g_mora_ag.gen;
    }
    return out;
}

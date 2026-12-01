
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
    MORA_AG_CROSS_ENTROPY
};

typedef struct {
    int op;
    int sub_op;
    bool is_scalar;
    bool scalar_left;
    bool has_grad_tensor;
    int32_t a;
    int32_t b;
    float grad_scalar;
    float *grad_tensor;
    MoraTensor a_val;
    MoraTensor b_val;
    MoraTensor out_val;
    float a_scalar;
    float b_scalar;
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

#define MORA_MCP_MAX_TOOLS 128

typedef const char *(*MoraMcpAdapterFn)(
    MoraArenaPool *pool,
    const char *args_json,
    bool *is_object_out,
    bool *is_plain_text_out,
    bool *parse_err_out,
    const char **err_msg_out
);

typedef struct {
    const char *name;
    const char *description;
    const char *input_json_schema;
    MoraMcpAdapterFn adapter;
} MoraMcpTool;

static MoraMcpTool g_mora_mcp_tools[MORA_MCP_MAX_TOOLS];
static size_t g_mora_mcp_tool_count = 0;

static void mora_mcp_register_tool(
    const char *name,
    const char *description,
    const char *input_json_schema,
    MoraMcpAdapterFn adapter
) {
    const char *tname = name ? name : "";
    for (size_t i = 0; i < g_mora_mcp_tool_count; i++) {
        if (strcmp(g_mora_mcp_tools[i].name, tname) == 0) {
            g_mora_mcp_tools[i].description = description ? description : "";
            g_mora_mcp_tools[i].input_json_schema = input_json_schema ? input_json_schema : "{}";
            g_mora_mcp_tools[i].adapter = adapter;
            return;
        }
    }
    if (g_mora_mcp_tool_count >= MORA_MCP_MAX_TOOLS) {
        fprintf(stderr, "error[E0401]: jumlah tool MCP melebihi batas %d\n", MORA_MCP_MAX_TOOLS);
        exit(1);
    }
    g_mora_mcp_tools[g_mora_mcp_tool_count].name = tname;
    g_mora_mcp_tools[g_mora_mcp_tool_count].description = description ? description : "";
    g_mora_mcp_tools[g_mora_mcp_tool_count].input_json_schema = input_json_schema ? input_json_schema : "{}";
    g_mora_mcp_tools[g_mora_mcp_tool_count].adapter = adapter;
    g_mora_mcp_tool_count++;
}

static const char *mora_mcp_err_json(MoraArena *a, const char *id_raw, int64_t code, const char *msg) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    mora_sb_push_str(&sb, "{\"jsonrpc\":\"2.0\",\"id\":");
    mora_sb_push_str(&sb, (id_raw && id_raw[0]) ? id_raw : "null");
    mora_sb_push_str(&sb, ",\"error\":{\"code\":");
    char cbuf[32];
    snprintf(cbuf, sizeof(cbuf), "%lld", (long long)code);
    mora_sb_push_str(&sb, cbuf);
    mora_sb_push_str(&sb, ",\"message\":");
    mora_json_write_escaped_str(&sb, msg ? msg : "");
    mora_sb_push_str(&sb, "}}");
    return mora_sb_finish(a, &sb);
}

static const char *mora_mcp_ok_json(MoraArena *a, const char *id_raw, const char *result_raw) {
    MoraStrBuf sb;
    mora_sb_init(&sb);
    mora_sb_push_str(&sb, "{\"jsonrpc\":\"2.0\",\"id\":");
    mora_sb_push_str(&sb, (id_raw && id_raw[0]) ? id_raw : "null");
    mora_sb_push_str(&sb, ",\"result\":");
    mora_sb_push_str(&sb, (result_raw && result_raw[0]) ? result_raw : "null");
    mora_sb_push_bytes(&sb, "}", 1);
    return mora_sb_finish(a, &sb);
}

typedef struct {
    bool is_object;
    const char *jsonrpc_ver;
    const char *method;
    bool has_id;
    const char *id_raw;
    bool has_params;
    const char *params_raw;
    const char *call_name;
    const char *call_args_raw;
    const char *init_proto;
    bool params_is_object;
} MoraMcpParsedReq;

static void mora_mcp_parse_envelope(MoraArena *a, const char *trimmed, MoraMcpParsedReq *out) {
    memset(out, 0, sizeof(*out));
    MoraJsonCur cur = { trimmed };
    mora_json_ws(&cur);
    if (*cur.p != '{') {
        out->is_object = false;
        mora_json_skip_value(&cur);
        mora_json_ws(&cur);
        if (*cur.p != '\0') mora_json_fail("karakter sisa JSON");
        return;
    }
    out->is_object = true;
    cur.p++;
    mora_json_ws(&cur);
    if (*cur.p != '}') {
        for (;;) {
            const char *k = mora_json_parse_str(&cur, a);
            mora_json_ws(&cur);
            if (*cur.p != ':') mora_json_fail("mengharapkan ':'");
            cur.p++;
            if (strcmp(k, "jsonrpc") == 0) {
                mora_json_ws(&cur);
                if (*cur.p == '"') out->jsonrpc_ver = mora_json_parse_str(&cur, a);
                else { out->jsonrpc_ver = NULL; mora_json_skip_value(&cur); }
            } else if (strcmp(k, "method") == 0) {
                mora_json_ws(&cur);
                if (*cur.p == '"') out->method = mora_json_parse_str(&cur, a);
                else { out->method = NULL; mora_json_skip_value(&cur); }
            } else if (strcmp(k, "id") == 0) {
                out->has_id = true;
                out->id_raw = mora_json_parse_raw_slice(&cur, a);
            } else if (strcmp(k, "params") == 0) {
                out->has_params = true;
                out->params_raw = mora_json_parse_raw_slice(&cur, a);
            } else {
                mora_json_skip_value(&cur);
            }
            mora_json_ws(&cur);
            if (*cur.p == ',') { cur.p++; continue; }
            if (*cur.p == '}') break;
            mora_json_fail("objek JSON-RPC tidak ditutup");
        }
    }
    cur.p++;
    mora_json_ws(&cur);
    if (*cur.p != '\0') mora_json_fail("karakter sisa setelah objek JSON-RPC");

    if (out->has_params && out->params_raw) {
        MoraJsonCur pc = { out->params_raw };
        mora_json_ws(&pc);
        if (*pc.p == '{') {
            out->params_is_object = true;
            pc.p++;
            mora_json_ws(&pc);
            if (*pc.p != '}') {
                for (;;) {
                    const char *pk = mora_json_parse_str(&pc, a);
                    mora_json_ws(&pc);
                    if (*pc.p != ':') mora_json_fail("mengharapkan ':' di params");
                    pc.p++;
                    if (strcmp(pk, "name") == 0) {
                        mora_json_ws(&pc);
                        if (*pc.p == '"') out->call_name = mora_json_parse_str(&pc, a);
                        else mora_json_skip_value(&pc);
                    } else if (strcmp(pk, "arguments") == 0) {
                        const char *arg_slice = mora_json_parse_raw_slice(&pc, a);
                        if (strcmp(arg_slice, "null") != 0) out->call_args_raw = arg_slice;
                    } else if (strcmp(pk, "protocolVersion") == 0) {
                        mora_json_ws(&pc);
                        if (*pc.p == '"') out->init_proto = mora_json_parse_str(&pc, a);
                        else mora_json_skip_value(&pc);
                    } else {
                        mora_json_skip_value(&pc);
                    }
                    mora_json_ws(&pc);
                    if (*pc.p == ',') { pc.p++; continue; }
                    if (*pc.p == '}') break;
                    mora_json_fail("objek params tidak ditutup");
                }
            }
        }
    }
}

static const char *mora_mcp_dispatch_jsonrpc(
    MoraArena *a,
    MoraArenaPool *pool,
    const char *body,
    const char *server_name,
    const char *server_version
) {
    const char *raw = body ? body : "";
    while (*raw == ' ' || *raw == '\t' || *raw == '\n' || *raw == '\r') raw++;
    size_t rlen = strlen(raw);
    while (rlen > 0 && (raw[rlen - 1] == ' ' || raw[rlen - 1] == '\t' || raw[rlen - 1] == '\n' || raw[rlen - 1] == '\r')) {
        rlen--;
    }
    if (rlen == 0) {
        return mora_mcp_err_json(a, "null", -32700, "Parse error: empty JSON-RPC body");
    }
    char *trimmed = (char *)mora_arena_alloc(a, rlen + 1u);
    memcpy(trimmed, raw, rlen);
    trimmed[rlen] = '\0';

    MoraMcpParsedReq req;
    // The HTTP server may already hold the catch; restore it after this parse.
    jmp_buf outer_jmp;
    bool outer_catch = g_mora_json_catch;
    memcpy(&outer_jmp, &g_mora_json_jmp, sizeof(jmp_buf));
    g_mora_json_catch = true;
    if (setjmp(g_mora_json_jmp) != 0) {
        g_mora_json_catch = outer_catch;
        memcpy(&g_mora_json_jmp, &outer_jmp, sizeof(jmp_buf));
        const char *emsg = g_mora_json_err_msg ? g_mora_json_err_msg : "invalid JSON";
        MoraStrBuf eb;
        mora_sb_init(&eb);
        mora_sb_push_str(&eb, "Parse error: ");
        mora_sb_push_str(&eb, emsg);
        const char *full_err = mora_sb_finish(a, &eb);
        return mora_mcp_err_json(a, "null", -32700, full_err);
    }
    mora_mcp_parse_envelope(a, trimmed, &req);
    g_mora_json_catch = outer_catch;
    memcpy(&g_mora_json_jmp, &outer_jmp, sizeof(jmp_buf));

    if (!req.is_object) {
        return mora_mcp_err_json(a, "null", -32600, "Invalid Request: JSON-RPC message must be an object");
    }
    if (!req.method) {
        return mora_mcp_err_json(a, req.has_id ? req.id_raw : "null", -32600, "Invalid Request: missing 'method'");
    }
    if (!req.has_id) {
        return "";
    }
    if (strcmp(req.id_raw, "null") == 0 && strncmp(req.method, "notifications/", 12) == 0) {
        return "";
    }
    if (!req.jsonrpc_ver || strcmp(req.jsonrpc_ver, "2.0") != 0) {
        return mora_mcp_err_json(a, req.id_raw, -32600, "Invalid Request: 'jsonrpc' must be '2.0'");
    }

    if (strcmp(req.method, "initialize") == 0) {
        const char *proto = (req.init_proto && strcmp(req.init_proto, "2024-11-05") == 0)
            ? "2024-11-05"
            : "2025-03-26";
        MoraStrBuf sb;
        mora_sb_init(&sb);
        mora_sb_push_str(&sb, "{\"protocolVersion\":");
        mora_json_write_escaped_str(&sb, proto);
        mora_sb_push_str(&sb, ",\"capabilities\":{\"tools\":{\"listChanged\":false}},\"serverInfo\":{\"name\":");
        mora_json_write_escaped_str(&sb, server_name ? server_name : "");
        mora_sb_push_str(&sb, ",\"version\":");
        mora_json_write_escaped_str(&sb, server_version ? server_version : "");
        mora_sb_push_str(&sb, "}}");
        return mora_mcp_ok_json(a, req.id_raw, mora_sb_finish(a, &sb));
    }

    if (strcmp(req.method, "ping") == 0) {
        return mora_mcp_ok_json(a, req.id_raw, "{}");
    }

    if (strcmp(req.method, "tools/list") == 0) {
        MoraStrBuf sb;
        mora_sb_init(&sb);
        mora_sb_push_str(&sb, "{\"tools\":[");
        for (size_t i = 0; i < g_mora_mcp_tool_count; i++) {
            if (i > 0) mora_sb_push_bytes(&sb, ",", 1);
            mora_sb_push_str(&sb, "{\"name\":");
            mora_json_write_escaped_str(&sb, g_mora_mcp_tools[i].name);
            mora_sb_push_str(&sb, ",\"description\":");
            mora_json_write_escaped_str(&sb, g_mora_mcp_tools[i].description);
            mora_sb_push_str(&sb, ",\"inputSchema\":");
            mora_sb_push_str(&sb, g_mora_mcp_tools[i].input_json_schema);
            mora_sb_push_bytes(&sb, "}", 1);
        }
        mora_sb_push_str(&sb, "]}");
        return mora_mcp_ok_json(a, req.id_raw, mora_sb_finish(a, &sb));
    }

    if (strcmp(req.method, "tools/call") == 0) {
        if (!req.params_is_object) {
            return mora_mcp_err_json(a, req.id_raw, -32602, "Invalid params: missing 'params' object for tools/call");
        }
        if (!req.call_name) {
            return mora_mcp_err_json(a, req.id_raw, -32602, "Invalid params: missing tool 'name'");
        }
        const MoraMcpTool *tool = NULL;
        for (size_t i = 0; i < g_mora_mcp_tool_count; i++) {
            if (strcmp(g_mora_mcp_tools[i].name, req.call_name) == 0) {
                tool = &g_mora_mcp_tools[i];
                break;
            }
        }
        if (!tool) {
            MoraStrBuf eb;
            mora_sb_init(&eb);
            mora_sb_push_str(&eb, "Unknown tool '");
            mora_sb_push_str(&eb, req.call_name);
            mora_sb_push_bytes(&eb, "'", 1);
            return mora_mcp_err_json(a, req.id_raw, -32602, mora_sb_finish(a, &eb));
        }

        const char *args_raw = req.call_args_raw ? req.call_args_raw : "{}";
        bool is_obj = false;
        bool is_plain = false;
        bool parse_err = false;
        const char *err_msg = NULL;
        const char *out_str = tool->adapter(pool, args_raw, &is_obj, &is_plain, &parse_err, &err_msg);
        if (parse_err) {
            MoraStrBuf eb;
            mora_sb_init(&eb);
            mora_sb_push_str(&eb, "Invalid tool arguments for '");
            mora_sb_push_str(&eb, req.call_name);
            mora_sb_push_str(&eb, "': ");
            mora_sb_push_str(&eb, err_msg ? err_msg : "invalid arguments");
            return mora_mcp_err_json(a, req.id_raw, -32602, mora_sb_finish(a, &eb));
        }

        MoraStrBuf sb;
        mora_sb_init(&sb);
        mora_sb_push_str(&sb, "{\"content\":[{\"type\":\"text\",\"text\":");
        mora_json_write_escaped_str(&sb, out_str ? out_str : "");
        mora_sb_push_str(&sb, "}]");
        if (is_obj && !is_plain && out_str && out_str[0]) {
            mora_sb_push_str(&sb, ",\"structuredContent\":");
            mora_sb_push_str(&sb, out_str);
        }
        mora_sb_push_str(&sb, ",\"isError\":false}");
        return mora_mcp_ok_json(a, req.id_raw, mora_sb_finish(a, &sb));
    }

    MoraStrBuf mb;
    mora_sb_init(&mb);
    mora_sb_push_str(&mb, "Method not found: ");
    mora_sb_push_str(&mb, req.method);
    return mora_mcp_err_json(a, req.id_raw, -32601, mora_sb_finish(a, &mb));
}

static bool mora_mcp_read_line(FILE *fp, MoraStrBuf *sb) {
    sb->len = 0;
    if (sb->buf) sb->buf[0] = '\0';
    int ch = fgetc(fp);
    if (ch == EOF) return false;
    while (ch != EOF) {
        char c = (char)ch;
        mora_sb_push_bytes(sb, &c, 1u);
        if (c == '\n') break;
        ch = fgetc(fp);
    }
    return true;
}

static size_t mora_mcp_trim_bounds(const char *s, size_t len, size_t *out_start) {
    size_t st = 0;
    while (st < len && (s[st] == ' ' || s[st] == '\t' || s[st] == '\r' || s[st] == '\n')) st++;
    size_t ed = len;
    while (ed > st && (s[ed - 1] == ' ' || s[ed - 1] == '\t' || s[ed - 1] == '\r' || s[ed - 1] == '\n')) ed--;
    *out_start = st;
    return ed - st;
}

static char *mora_mcp_read_stdin_frame(FILE *fp, MoraStrBuf *line_sb) {
    for (;;) {
        if (!mora_mcp_read_line(fp, line_sb)) return NULL;
        size_t st = 0;
        size_t tlen = mora_mcp_trim_bounds(line_sb->buf ? line_sb->buf : "", line_sb->len, &st);
        if (tlen == 0) continue;
        const char *trimmed = line_sb->buf + st;
        const char *colon = (const char *)memchr(trimmed, ':', tlen);
        if (colon) {
            size_t klen = (size_t)(colon - trimmed);
            while (klen > 0 && (trimmed[klen - 1] == ' ' || trimmed[klen - 1] == '\t')) klen--;
            if (klen == 14) {
                char low[15];
                for (size_t i = 0; i < 14; i++) {
                    unsigned char uc = (unsigned char)trimmed[i];
                    low[i] = (uc >= 'A' && uc <= 'Z') ? (char)(uc + 32u) : (char)uc;
                }
                low[14] = '\0';
                if (strcmp(low, "content-length") == 0) {
                    const char *vp = colon + 1;
                    size_t vlen = (size_t)((trimmed + tlen) - vp);
                    while (vlen > 0 && (*vp == ' ' || *vp == '\t')) { vp++; vlen--; }
                    char num[32];
                    if (vlen >= sizeof(num)) {
                        fprintf(stderr, "error[E0401]: header Content-Length MCP tidak valid\n");
                        exit(1);
                    }
                    memcpy(num, vp, vlen);
                    num[vlen] = '\0';
                    char *endp = NULL;
                    unsigned long long cl = strtoull(num, &endp, 10);
                    if (endp == num || *endp != '\0' || cl > 16ULL * 1024ULL * 1024ULL) {
                        fprintf(stderr, "error[E0401]: ukuran payload stdin MCP tidak valid atau melebihi 16 MiB\n");
                        exit(1);
                    }
                    for (;;) {
                        if (!mora_mcp_read_line(fp, line_sb)) {
                            fprintf(stderr, "error[E0401]: EOF sebelum header Content-Length MCP selesai\n");
                            exit(1);
                        }
                        size_t bst = 0;
                        if (mora_mcp_trim_bounds(line_sb->buf ? line_sb->buf : "", line_sb->len, &bst) == 0) {
                            break;
                        }
                    }
                    size_t nbytes = (size_t)cl;
                    char *payload = (char *)malloc(nbytes + 1u);
                    if (!payload) { fprintf(stderr, "mora native OOM (mcp frame)\n"); exit(1); }
                    size_t got = 0;
                    while (got < nbytes) {
                        size_t r = fread(payload + got, 1u, nbytes - got, fp);
                        if (r == 0) {
                            free(payload);
                            fprintf(stderr, "error[E0401]: gagal membaca body payload MCP\n");
                            exit(1);
                        }
                        got += r;
                    }
                    payload[nbytes] = '\0';
                    return payload;
                }
            }
        }
        char *payload = (char *)malloc(tlen + 1u);
        if (!payload) { fprintf(stderr, "mora native OOM (mcp line)\n"); exit(1); }
        memcpy(payload, trimmed, tlen);
        payload[tlen] = '\0';
        return payload;
    }
}

static void mora_mcp_serve_stdio(
    MoraArenaPool *pool,
    const char *server_name,
    const char *server_version
) {
    MoraStrBuf line_sb;
    mora_sb_init(&line_sb);
    for (;;) {
        char *payload = mora_mcp_read_stdin_frame(stdin, &line_sb);
        if (!payload) break;
        const char *resp = mora_mcp_dispatch_jsonrpc(
            &g_mora_sys_arena,
            pool,
            payload,
            server_name,
            server_version
        );
        free(payload);
        if (resp && resp[0] != '\0') {
            size_t rlen = strlen(resp);
            fwrite(resp, 1u, rlen, stdout);
            fputc('\n', stdout);
            fflush(stdout);
        }
    }
    free(line_sb.buf);
}

#ifdef MORA_HAS_HTTP
static const char *g_mora_mcp_http_name = "mora-mcp";
static const char *g_mora_mcp_http_version = "0.1.0";

static MoraHttpResponse mora_mcp_http_handler(MoraArenaPool *pool, MoraHttpRequest req) {
    MoraMap empty_hdrs;
    empty_hdrs.buf = NULL;
    if (strcmp(req.f_method, "GET") == 0 && strcmp(req.f_path, "/health") == 0) {
        MoraStrBuf sb;
        mora_sb_init(&sb);
        mora_sb_push_str(&sb, "{\"status\":\"ok\",\"server\":");
        mora_json_write_escaped_str(&sb, g_mora_mcp_http_name);
        mora_sb_push_str(&sb, ",\"version\":");
        mora_json_write_escaped_str(&sb, g_mora_mcp_http_version);
        mora_sb_push_str(&sb, ",\"tools\":");
        char tbuf[32];
        snprintf(tbuf, sizeof(tbuf), "%zu", g_mora_mcp_tool_count);
        mora_sb_push_str(&sb, tbuf);
        mora_sb_push_bytes(&sb, "}", 1);
        return mora_http_make_response(
            200,
            "application/json",
            mora_sb_finish(&g_mora_sys_arena, &sb),
            empty_hdrs,
            false
        );
    }
    if (strcmp(req.f_method, "POST") == 0 &&
        (strcmp(req.f_path, "/mcp") == 0 || strcmp(req.f_path, "/") == 0)) {
        const char *resp = mora_mcp_dispatch_jsonrpc(
            &g_mora_sys_arena,
            pool,
            req.f_body,
            g_mora_mcp_http_name,
            g_mora_mcp_http_version
        );
        if (!resp || resp[0] == '\0') {
            return mora_http_make_response(202, "application/json", "", empty_hdrs, false);
        }
        return mora_http_make_response(200, "application/json", resp, empty_hdrs, false);
    }
    return mora_http_make_response(404, "application/json", "{\"error\":\"Not Found\"}", empty_hdrs, false);
}

static void mora_mcp_serve_http(
    MoraArenaPool *pool,
    const char *addr,
    const char *server_name,
    const char *server_version,
    int64_t workers
) {
    g_mora_mcp_http_name = server_name ? server_name : "mora-mcp";
    g_mora_mcp_http_version = server_version ? server_version : "0.1.0";
    mora_http_serve_raw(pool, addr, mora_mcp_http_handler, workers);
}
#endif

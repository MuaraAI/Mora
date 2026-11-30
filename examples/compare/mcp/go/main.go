package main

/*
#cgo LDFLAGS: -lsqlite3
#include <sqlite3.h>
#include <stdlib.h>

static int bind_blob_copy(sqlite3_stmt *stmt, int idx, const void *data, int n) {
    return sqlite3_bind_blob(stmt, idx, data, n, SQLITE_TRANSIENT);
}
static int bind_text_copy(sqlite3_stmt *stmt, int idx, const char *s) {
    return sqlite3_bind_text(stmt, idx, s, -1, SQLITE_TRANSIENT);
}
*/
import "C"
import (
	"bufio"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"sort"
	"strings"
	"time"
	"unsafe"
)

type SaveNoteInput struct {
	ID    string `json:"id"`
	Title string `json:"title"`
	Body  string `json:"body"`
	Tags  string `json:"tags"`
}

type SaveNoteResult struct {
	SavedID    string `json:"saved_id"`
	TotalNotes int    `json:"total_notes"`
}

type SearchInput struct {
	Query string `json:"query"`
	K     int    `json:"k"`
}

type SearchHit struct {
	ID    string  `json:"id"`
	Title string  `json:"title"`
	Tags  string  `json:"tags"`
	Score float32 `json:"score"`
}

type SearchResult struct {
	Hits     []SearchHit `json:"hits"`
	TopTitle string      `json:"top_title"`
}

func dbPath() string {
	if v := strings.TrimSpace(os.Getenv("MORA_BRAIN_DB")); v != "" {
		return v
	}
	return "./second_brain.db"
}

func sqliteExec(db *C.sqlite3, sql string) error {
	cs := C.CString(sql)
	defer C.free(unsafe.Pointer(cs))
	var errmsg *C.char
	rc := C.sqlite3_exec(db, cs, nil, nil, &errmsg)
	if rc != C.SQLITE_OK {
		msg := "sqlite error"
		if errmsg != nil {
			msg = C.GoString(errmsg)
			C.sqlite3_free(unsafe.Pointer(errmsg))
		}
		return fmt.Errorf("%s", msg)
	}
	return nil
}

func sqlitePrepare(db *C.sqlite3, sql string) (*C.sqlite3_stmt, error) {
	cs := C.CString(sql)
	defer C.free(unsafe.Pointer(cs))
	var stmt *C.sqlite3_stmt
	if rc := C.sqlite3_prepare_v2(db, cs, -1, &stmt, nil); rc != C.SQLITE_OK {
		return nil, fmt.Errorf("%s", C.GoString(C.sqlite3_errmsg(db)))
	}
	return stmt, nil
}

func bindText(stmt *C.sqlite3_stmt, idx int, val string) {
	cs := C.CString(val)
	defer C.free(unsafe.Pointer(cs))
	C.bind_text_copy(stmt, C.int(idx), cs)
}

func bit(lower, word string) float32 {
	if strings.Contains(lower, word) {
		return 1.0
	}
	return 0.0
}

func embedLocal(text string) [8]float32 {
	lo := strings.ToLower(text)
	return [8]float32{
		bit(lo, "mora") + bit(lo, "rust") + bit(lo, "compiler"),
		bit(lo, "sqlite") + bit(lo, "database") + bit(lo, "db") + bit(lo, "vector"),
		bit(lo, "mcp") + bit(lo, "server") + bit(lo, "stdio") + bit(lo, "http"),
		bit(lo, "agent") + bit(lo, "llm") + bit(lo, "rag"),
		bit(lo, "tensor") + bit(lo, "simd") + bit(lo, "matmul"),
		bit(lo, "deploy") + bit(lo, "linux") + bit(lo, "binary"),
		bit(lo, "note") + bit(lo, "brain") + bit(lo, "memory") + bit(lo, "search"),
		0.05,
	}
}

func cosine(a, b []float32) float32 {
	var dot, na, nb float32
	for i := 0; i < len(a) && i < len(b); i++ {
		dot += a[i] * b[i]
		na += a[i] * a[i]
		nb += b[i] * b[i]
	}
	denom := float32(math.Sqrt(float64(na)) * math.Sqrt(float64(nb)))
	if denom == 0 {
		return 0
	}
	return dot / denom
}

func saveNote(db *C.sqlite3, inp SaveNoteInput) (SaveNoteResult, error) {
	ins, err := sqlitePrepare(db, "INSERT OR REPLACE INTO notes (id, title, body, tags, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)")
	if err != nil {
		return SaveNoteResult{}, err
	}
	defer C.sqlite3_finalize(ins)
	bindText(ins, 1, inp.ID)
	bindText(ins, 2, inp.Title)
	bindText(ins, 3, inp.Body)
	bindText(ins, 4, inp.Tags)
	C.sqlite3_bind_int64(ins, 5, C.sqlite3_int64(time.Now().UnixMilli()))
	if rc := C.sqlite3_step(ins); rc != C.SQLITE_DONE {
		return SaveNoteResult{}, fmt.Errorf("%s", C.GoString(C.sqlite3_errmsg(db)))
	}

	vec := embedLocal(inp.Title + " " + inp.Body + " " + inp.Tags)
	var blob [32]byte
	for i, f := range vec {
		binary.LittleEndian.PutUint32(blob[i*4:(i+1)*4], math.Float32bits(f))
	}
	vstmt, err := sqlitePrepare(db, "INSERT OR REPLACE INTO note_vecs (key, dim, vec) VALUES (?1, ?2, ?3)")
	if err != nil {
		return SaveNoteResult{}, err
	}
	defer C.sqlite3_finalize(vstmt)
	bindText(vstmt, 1, inp.ID)
	C.sqlite3_bind_int64(vstmt, 2, 8)
	C.bind_blob_copy(vstmt, 3, unsafe.Pointer(&blob[0]), 32)
	if rc := C.sqlite3_step(vstmt); rc != C.SQLITE_DONE {
		return SaveNoteResult{}, fmt.Errorf("%s", C.GoString(C.sqlite3_errmsg(db)))
	}

	cstmt, err := sqlitePrepare(db, "SELECT COUNT(*) FROM note_vecs")
	if err != nil {
		return SaveNoteResult{}, err
	}
	defer C.sqlite3_finalize(cstmt)
	total := 0
	if C.sqlite3_step(cstmt) == C.SQLITE_ROW {
		total = int(C.sqlite3_column_int64(cstmt, 0))
	}
	return SaveNoteResult{SavedID: inp.ID, TotalNotes: total}, nil
}

func searchNotes(db *C.sqlite3, inp SearchInput) (SearchResult, error) {
	type scoredRow struct {
		idx   int
		key   string
		score float32
	}
	vstmt, err := sqlitePrepare(db, "SELECT key, vec FROM note_vecs ORDER BY rowid ASC")
	if err != nil {
		return SearchResult{}, err
	}
	defer C.sqlite3_finalize(vstmt)

	q := embedLocal(inp.Query)
	var scored []scoredRow
	idx := 0
	for C.sqlite3_step(vstmt) == C.SQLITE_ROW {
		key := C.GoString((*C.char)(unsafe.Pointer(C.sqlite3_column_text(vstmt, 0))))
		ptr := C.sqlite3_column_blob(vstmt, 1)
		nbytes := int(C.sqlite3_column_bytes(vstmt, 1))
		raw := C.GoBytes(ptr, C.int(nbytes))
		vec := make([]float32, nbytes/4)
		for i := range vec {
			vec[i] = math.Float32frombits(binary.LittleEndian.Uint32(raw[i*4 : (i+1)*4]))
		}
		scored = append(scored, scoredRow{idx: idx, key: key, score: cosine(vec, q[:])})
		idx++
	}
	if len(scored) == 0 || inp.K <= 0 {
		return SearchResult{Hits: []SearchHit{}, TopTitle: ""}, nil
	}
	sort.Slice(scored, func(i, j int) bool {
		if scored[i].score != scored[j].score {
			return scored[i].score > scored[j].score
		}
		return scored[i].idx < scored[j].idx
	})
	limit := inp.K
	if limit > len(scored) {
		limit = len(scored)
	}

	qstmt, err := sqlitePrepare(db, "SELECT id, title, tags FROM notes WHERE id = ?1")
	if err != nil {
		return SearchResult{}, err
	}
	defer C.sqlite3_finalize(qstmt)

	hits := make([]SearchHit, 0, limit)
	for i := 0; i < limit; i++ {
		C.sqlite3_reset(qstmt)
		C.sqlite3_clear_bindings(qstmt)
		bindText(qstmt, 1, scored[i].key)
		if C.sqlite3_step(qstmt) == C.SQLITE_ROW {
			hits = append(hits, SearchHit{
				ID:    C.GoString((*C.char)(unsafe.Pointer(C.sqlite3_column_text(qstmt, 0)))),
				Title: C.GoString((*C.char)(unsafe.Pointer(C.sqlite3_column_text(qstmt, 1)))),
				Tags:  C.GoString((*C.char)(unsafe.Pointer(C.sqlite3_column_text(qstmt, 2)))),
				Score: scored[i].score,
			})
		}
	}
	top := ""
	if len(hits) > 0 {
		top = hits[0].Title
	}
	return SearchResult{Hits: hits, TopTitle: top}, nil
}

func main() {
	var db *C.sqlite3
	cpath := C.CString(dbPath())
	defer C.free(unsafe.Pointer(cpath))
	if rc := C.sqlite3_open(cpath, &db); rc != C.SQLITE_OK {
		panic("sqlite3_open failed")
	}
	defer C.sqlite3_close(db)

	if err := sqliteExec(db, `
		PRAGMA journal_mode=WAL;
		PRAGMA synchronous=NORMAL;
		CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, tags TEXT NOT NULL, created_ms INTEGER NOT NULL);
		CREATE TABLE IF NOT EXISTS note_vecs (key TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL);
	`); err != nil {
		panic(err)
	}

	scanner := bufio.NewScanner(os.Stdin)
	scanner.Buffer(make([]byte, 64*1024), 4*1024*1024)
	out := bufio.NewWriter(os.Stdout)

	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if line == "" {
			continue
		}
		var msg map[string]any
		if err := json.Unmarshal([]byte(line), &msg); err != nil {
			b, _ := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": nil, "error": map[string]any{"code": -32700, "message": err.Error()}})
			out.Write(b)
			out.WriteByte('\n')
			out.Flush()
			continue
		}
		method, _ := msg["method"].(string)
		idVal, hasID := msg["id"]
		if !hasID || (idVal == nil && strings.HasPrefix(method, "notifications/")) {
			continue
		}
		var resp map[string]any
		switch method {
		case "initialize":
			resp = map[string]any{
				"jsonrpc": "2.0",
				"id":      idVal,
				"result": map[string]any{
					"protocolVersion": "2025-03-26",
					"capabilities":    map[string]any{"tools": map[string]any{"listChanged": false}},
					"serverInfo":      map[string]any{"name": "mora-second-brain", "version": "0.1.0"},
				},
			}
		case "ping":
			resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{}}
		case "tools/list":
			resp = map[string]any{
				"jsonrpc": "2.0",
				"id":      idVal,
				"result": map[string]any{
					"tools": []map[string]any{
						{
							"name":        "save_note",
							"description": "Save or update a note and its vector embedding in SQLite",
							"inputSchema": map[string]any{
								"type":                 "object",
								"properties":           map[string]any{"id": map[string]string{"type": "string"}, "title": map[string]string{"type": "string"}, "body": map[string]string{"type": "string"}, "tags": map[string]string{"type": "string"}},
								"required":             []string{"id", "title", "body", "tags"},
								"additionalProperties": false,
							},
						},
						{
							"name":        "search_notes",
							"description": "Rank stored notes using cosine similarity and Top-K retrieval",
							"inputSchema": map[string]any{
								"type":                 "object",
								"properties":           map[string]any{"query": map[string]string{"type": "string"}, "k": map[string]string{"type": "integer"}},
								"required":             []string{"query", "k"},
								"additionalProperties": false,
							},
						},
					},
				},
			}
		case "tools/call":
			paramsMap, _ := msg["params"].(map[string]any)
			tname, _ := paramsMap["name"].(string)
			rawArgs, _ := json.Marshal(paramsMap["arguments"])
			switch tname {
			case "save_note":
				var inp SaveNoteInput
				if err := json.Unmarshal(rawArgs, &inp); err != nil {
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": err.Error()}}, "isError": true}}
				} else if res, err := saveNote(db, inp); err != nil {
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": err.Error()}}, "isError": true}}
				} else {
					rb, _ := json.Marshal(res)
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": string(rb)}}, "structuredContent": res, "isError": false}}
				}
			case "search_notes":
				var inp SearchInput
				if err := json.Unmarshal(rawArgs, &inp); err != nil {
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": err.Error()}}, "isError": true}}
				} else if res, err := searchNotes(db, inp); err != nil {
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": err.Error()}}, "isError": true}}
				} else {
					rb, _ := json.Marshal(res)
					resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "result": map[string]any{"content": []map[string]string{{"type": "text", "text": string(rb)}}, "structuredContent": res, "isError": false}}
				}
			default:
				resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "error": map[string]any{"code": -32602, "message": "Unknown tool"}}
			}
		default:
			resp = map[string]any{"jsonrpc": "2.0", "id": idVal, "error": map[string]any{"code": -32601, "message": "Method not found"}}
		}
		b, _ := json.Marshal(resp)
		out.Write(b)
		out.WriteByte('\n')
		out.Flush()
	}
}

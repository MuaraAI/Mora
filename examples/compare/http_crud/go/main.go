package main

/*
#cgo LDFLAGS: -lsqlite3
#include <sqlite3.h>
#include <stdlib.h>

static int bind_text_copy(sqlite3_stmt *stmt, int idx, const char *s) {
    return sqlite3_bind_text(stmt, idx, s, -1, SQLITE_TRANSIENT);
}
*/
import "C"
import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"sync"
	"unsafe"
)

type HealthOut struct {
	OK bool `json:"ok"`
}

type CreateItem struct {
	Name  string `json:"name"`
	Value int64  `json:"value"`
}

type ItemRow struct {
	ID    int64  `json:"id"`
	Name  string `json:"name"`
	Value int64  `json:"value"`
}

type ItemsOut struct {
	Items []ItemRow `json:"items"`
}

type CountRow struct {
	Cnt int64 `json:"cnt"`
}

var (
	dbMu sync.Mutex
	db   *C.sqlite3
)

func execSQL(sqlStr string) error {
	cSQL := C.CString(sqlStr)
	defer C.free(unsafe.Pointer(cSQL))
	var errMsg *C.char
	rc := C.sqlite3_exec(db, cSQL, nil, nil, &errMsg)
	if rc != C.SQLITE_OK {
		msg := ""
		if errMsg != nil {
			msg = C.GoString(errMsg)
			C.sqlite3_free(unsafe.Pointer(errMsg))
		}
		return fmt.Errorf("sqlite3_exec failed (%d): %s", int(rc), msg)
	}
	return nil
}

func envOr(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	b, _ := json.Marshal(v)
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_, _ = w.Write(b)
}

func main() {
	dbPath := envOr("DB_PATH", "/tmp/go_crud.db")
	cPath := C.CString(dbPath)
	defer C.free(unsafe.Pointer(cPath))
	if rc := C.sqlite3_open(cPath, &db); rc != C.SQLITE_OK {
		fmt.Fprintf(os.Stderr, "sqlite3_open failed: %d\n", int(rc))
		os.Exit(1)
	}
	defer C.sqlite3_close(db)

	if err := execSQL("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;"); err != nil {
		fmt.Fprintf(os.Stderr, "%v\n", err)
		os.Exit(1)
	}
	if err := execSQL("CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, value INTEGER NOT NULL);"); err != nil {
		fmt.Fprintf(os.Stderr, "%v\n", err)
		os.Exit(1)
	}

	mux := http.NewServeMux()
	mux.HandleFunc("/health", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			http.Error(w, "not found", http.StatusNotFound)
			return
		}
		writeJSON(w, http.StatusOK, HealthOut{OK: true})
	})

	mux.HandleFunc("/items", func(w http.ResponseWriter, r *http.Request) {
		switch r.Method {
		case http.MethodPost:
			body, err := io.ReadAll(r.Body)
			if err != nil {
				http.Error(w, "bad body", http.StatusBadRequest)
				return
			}
			var in CreateItem
			if err := json.Unmarshal(body, &in); err != nil {
				http.Error(w, "bad json", http.StatusBadRequest)
				return
			}
			dbMu.Lock()
			cSQL := C.CString("INSERT INTO items (name, value) VALUES (?1, ?2)")
			var stmt *C.sqlite3_stmt
			rc := C.sqlite3_prepare_v2(db, cSQL, -1, &stmt, nil)
			C.free(unsafe.Pointer(cSQL))
			if rc == C.SQLITE_OK {
				cName := C.CString(in.Name)
				C.bind_text_copy(stmt, 1, cName)
				C.free(unsafe.Pointer(cName))
				C.sqlite3_bind_int64(stmt, 2, C.sqlite3_int64(in.Value))
				C.sqlite3_step(stmt)
				C.sqlite3_finalize(stmt)
			}
			dbMu.Unlock()
			writeJSON(w, http.StatusCreated, HealthOut{OK: true})

		case http.MethodGet:
			dbMu.Lock()
			cSQL := C.CString("SELECT id, name, value FROM items ORDER BY id DESC LIMIT 20")
			var stmt *C.sqlite3_stmt
			rc := C.sqlite3_prepare_v2(db, cSQL, -1, &stmt, nil)
			C.free(unsafe.Pointer(cSQL))
			rows := make([]ItemRow, 0, 20)
			if rc == C.SQLITE_OK {
				for C.sqlite3_step(stmt) == C.SQLITE_ROW {
					id := int64(C.sqlite3_column_int64(stmt, 0))
					name := C.GoString((*C.char)(unsafe.Pointer(C.sqlite3_column_text(stmt, 1))))
					val := int64(C.sqlite3_column_int64(stmt, 2))
					rows = append(rows, ItemRow{ID: id, Name: name, Value: val})
				}
				C.sqlite3_finalize(stmt)
			}
			dbMu.Unlock()
			writeJSON(w, http.StatusOK, ItemsOut{Items: rows})

		default:
			http.Error(w, "not found", http.StatusNotFound)
		}
	})

	mux.HandleFunc("/items/count", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			http.Error(w, "not found", http.StatusNotFound)
			return
		}
		dbMu.Lock()
		cSQL := C.CString("SELECT COUNT(*) FROM items")
		var stmt *C.sqlite3_stmt
		rc := C.sqlite3_prepare_v2(db, cSQL, -1, &stmt, nil)
		C.free(unsafe.Pointer(cSQL))
		var cnt int64
		if rc == C.SQLITE_OK {
			if C.sqlite3_step(stmt) == C.SQLITE_ROW {
				cnt = int64(C.sqlite3_column_int64(stmt, 0))
			}
			C.sqlite3_finalize(stmt)
		}
		dbMu.Unlock()
		writeJSON(w, http.StatusOK, CountRow{Cnt: cnt})
	})

	port := envOr("PORT", "18080")
	srv := &http.Server{
		Addr:    "127.0.0.1:" + port,
		Handler: mux,
	}
	if err := srv.ListenAndServe(); err != nil {
		fmt.Fprintf(os.Stderr, "listen failed: %v\n", err)
		os.Exit(1)
	}
}

;;; mora-mode.el --- Major mode for Mora (.mr) source files -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: Apache-2.0
;; Copyright 2026 MuaraAI

;;; Commentary:
;; Syntax highlighting and Eglot LSP integration for the Mora (.mr) programming language.

;;; Code:

(defvar mora-mode-syntax-table
  (let ((st (make-syntax-table)))
    (modify-syntax-entry ?/ ". 124b" st)
    (modify-syntax-entry ?* ". 23" st)
    (modify-syntax-entry ?\n "> b" st)
    (modify-syntax-entry ?\" "\"" st)
    (modify-syntax-entry ?_ "w" st)
    st)
  "Syntax table for `mora-mode'.")

(defconst mora-font-lock-keywords
  (let* ((kw-re (regexp-opt '("if" "else" "while" "for" "in" "break" "continue"
                              "return" "try" "catch" "spawn" "match" "select"
                              "default" "fn" "extern" "schema" "enum" "impl"
                              "import" "test" "let" "var") 'symbols))
         (type-re (regexp-opt '("f32" "i64" "bool" "str" "list" "map" "chan"
                                "Option" "Result" "Task" "Request" "Response"
                                "ProcResult" "ChildProc" "UnixListener"
                                "UnixStream" "error" "Self") 'symbols))
         (ns-re (concat "\\b"
                        (regexp-opt '("llm" "http" "json" "toml" "fs" "env"
                                      "gguf" "autograd" "py" "mcp" "db" "str"
                                      "time" "io" "os" "proc" "unix" "chan")
                                    t)
                        "\\s-*\\."))
         (builtin-re (regexp-opt '("rmsnorm" "silu" "rope" "embed" "cache_write"
                                   "kv_attention" "causal_attention" "swiglu_ffn"
                                   "zeros" "ones" "rand" "relu" "transpose"
                                   "exp" "log" "sigmoid" "tanh" "softmax"
                                   "argmax" "sum" "mean" "mse_loss"
                                   "cross_entropy" "l2_norm" "cosine_sim" "topk"
                                   "chan" "timeout" "assert" "assert_eq"
                                   "assert_near" "print" "len" "str" "int"
                                   "float" "append" "join")
                                 'symbols))
         (const-re (regexp-opt '("true" "false" "Some" "None" "Ok" "Err" "self") 'symbols)))
    `((,kw-re . font-lock-keyword-face)
      (,type-re . font-lock-type-face)
      (,ns-re 1 font-lock-preprocessor-face)
      (,builtin-re . font-lock-builtin-face)
      (,const-re . font-lock-constant-face)
      ("\\?[A-Za-z_][A-Za-z0-9_]*" . font-lock-variable-name-face)
      ("@" . font-lock-warning-face)))
  "Default highlighting expressions for `mora-mode'.")

;;;###autoload
(define-derived-mode mora-mode prog-mode "Mora"
  "Major mode for editing Mora (.mr) files."
  :syntax-table mora-mode-syntax-table
  (setq-local comment-start "// ")
  (setq-local comment-end "")
  (setq-local tab-width 4)
  (setq-local font-lock-defaults '(mora-font-lock-keywords)))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.mr\\'" . mora-mode))

(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs '(mora-mode . ("mora" "lsp"))))

(provide 'mora-mode)
;;; mora-mode.el ends here

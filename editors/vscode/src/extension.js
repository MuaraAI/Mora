// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 MuaraAI

const vscode = require("vscode");
const cp = require("child_process");

class MoraLspClient {
  constructor(executablePath, outputChannel, diagnosticCollection) {
    this.executablePath = executablePath;
    this.output = outputChannel;
    this.diagnostics = diagnosticCollection;
    this.process = null;
    this.buffer = Buffer.alloc(0);
    this.nextId = 1;
    this.pending = new Map();
    this.versions = new Map();
    this.readyPromise = null;
  }

  start() {
    if (this.readyPromise) {
      return this.readyPromise;
    }

    this.readyPromise = new Promise((resolve, reject) => {
      const child = cp.spawn(this.executablePath, ["lsp"], {
        stdio: ["pipe", "pipe", "pipe"],
      });
      this.process = child;

      child.stdout.on("data", (chunk) => this._onData(chunk));
      child.stderr.on("data", (chunk) => {
        this.output.appendLine(`[mora-lsp] ${chunk.toString("utf8").trimEnd()}`);
      });
      child.on("error", (err) => {
        this.output.appendLine(`Failed to start '${this.executablePath} lsp': ${err.message}`);
        this._rejectAll(err);
        reject(err);
      });
      child.on("exit", (code) => {
        this.output.appendLine(`mora lsp exited with code ${code}`);
        this.process = null;
        this.readyPromise = null;
        this._rejectAll(new Error(`mora lsp exited (${code})`));
      });

      const rootUri =
        vscode.workspace.workspaceFolders && vscode.workspace.workspaceFolders.length > 0
          ? vscode.workspace.workspaceFolders[0].uri.toString()
          : null;

      this.request("initialize", {
        processId: process.pid,
        rootUri,
        capabilities: {
          textDocument: {
            publishDiagnostics: {},
            hover: { contentFormat: ["markdown", "plaintext"] },
            definition: {},
            formatting: {},
            documentSymbol: { hierarchicalDocumentSymbolSupport: true },
            completion: {},
          },
        },
      })
        .then((res) => {
          this.notify("initialized", {});
          for (const doc of vscode.workspace.textDocuments) {
            if (doc.languageId === "mora") {
              this.didOpen(doc);
            }
          }
          resolve(res);
        })
        .catch(reject);
    });

    return this.readyPromise;
  }

  _rejectAll(err) {
    for (const [, entry] of this.pending) {
      entry.reject(err);
    }
    this.pending.clear();
  }

  _send(payload) {
    if (!this.process || !this.process.stdin.writable) {
      return false;
    }
    const body = Buffer.from(JSON.stringify(payload), "utf8");
    const header = Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, "ascii");
    this.process.stdin.write(Buffer.concat([header, body]));
    return true;
  }

  request(method, params) {
    return new Promise((resolve, reject) => {
      const id = this.nextId++;
      this.pending.set(id, { resolve, reject });
      const ok = this._send({ jsonrpc: "2.0", id, method, params });
      if (!ok) {
        this.pending.delete(id);
        reject(new Error("mora lsp process is not running"));
      }
    });
  }

  notify(method, params) {
    this._send({ jsonrpc: "2.0", method, params });
  }

  _onData(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (true) {
      const sep = this.buffer.indexOf("\r\n\r\n");
      if (sep === -1) {
        break;
      }
      const headerStr = this.buffer.slice(0, sep).toString("ascii");
      const match = /content-length:\s*(\d+)/i.exec(headerStr);
      if (!match) {
        this.buffer = this.buffer.slice(sep + 4);
        continue;
      }
      const len = Number.parseInt(match[1], 10);
      const totalLen = sep + 4 + len;
      if (this.buffer.length < totalLen) {
        break;
      }
      const bodyStr = this.buffer.slice(sep + 4, totalLen).toString("utf8");
      this.buffer = this.buffer.slice(totalLen);

      let msg;
      try {
        msg = JSON.parse(bodyStr);
      } catch (e) {
        this.output.appendLine(`Invalid JSON from mora lsp: ${e.message}`);
        continue;
      }

      if (Object.prototype.hasOwnProperty.call(msg, "id") && msg.id !== null) {
        const entry = this.pending.get(msg.id);
        if (entry) {
          this.pending.delete(msg.id);
          if (msg.error) {
            entry.reject(new Error(msg.error.message || "LSP error"));
          } else {
            entry.resolve(msg.result);
          }
        }
      } else if (msg.method === "textDocument/publishDiagnostics" && msg.params) {
        this._applyDiagnostics(msg.params);
      }
    }
  }

  _applyDiagnostics(params) {
    if (!params.uri) {
      return;
    }
    const uri = vscode.Uri.parse(params.uri);
    const converted = (params.diagnostics || []).map((d) => {
      const range = toVscodeRange(d.range);
      const sev =
        d.severity === 2
          ? vscode.DiagnosticSeverity.Warning
          : vscode.DiagnosticSeverity.Error;
      const diag = new vscode.Diagnostic(range, d.message || "", sev);
      if (d.code !== undefined) {
        diag.code = d.code;
      }
      diag.source = d.source || "mora";
      return diag;
    });
    this.diagnostics.set(uri, converted);
  }

  didOpen(doc) {
    const uri = doc.uri.toString();
    const version = (this.versions.get(uri) || 0) + 1;
    this.versions.set(uri, version);
    this.notify("textDocument/didOpen", {
      textDocument: {
        uri,
        languageId: "mora",
        version,
        text: doc.getText(),
      },
    });
  }

  didChange(doc) {
    const uri = doc.uri.toString();
    const version = (this.versions.get(uri) || 0) + 1;
    this.versions.set(uri, version);
    this.notify("textDocument/didChange", {
      textDocument: { uri, version },
      contentChanges: [{ text: doc.getText() }],
    });
  }

  didSave(doc) {
    this.notify("textDocument/didSave", {
      textDocument: { uri: doc.uri.toString() },
      text: doc.getText(),
    });
  }

  didClose(doc) {
    const uri = doc.uri.toString();
    this.versions.delete(uri);
    this.notify("textDocument/didClose", {
      textDocument: { uri },
    });
    this.diagnostics.delete(doc.uri);
  }

  async stop() {
    if (!this.process) {
      return;
    }
    try {
      await Promise.race([
        this.request("shutdown", null),
        new Promise((r) => setTimeout(r, 500)),
      ]);
      this.notify("exit", null);
    } catch (_) {
      // Ignore errors during shutdown
    }
    if (this.process) {
      this.process.kill();
      this.process = null;
    }
  }
}

function toVscodeRange(r) {
  return new vscode.Range(
    new vscode.Position(r.start.line, r.start.character),
    new vscode.Position(r.end.line, r.end.character)
  );
}

function toLspPos(pos) {
  return { line: pos.line, character: pos.character };
}

function toVscodeCompletionKind(lspKind) {
  switch (lspKind) {
    case 2:
      return vscode.CompletionItemKind.Method;
    case 3:
      return vscode.CompletionItemKind.Function;
    case 9:
      return vscode.CompletionItemKind.Module;
    case 14:
      return vscode.CompletionItemKind.Keyword;
    case 22:
      return vscode.CompletionItemKind.Struct;
    case 25:
      return vscode.CompletionItemKind.TypeParameter;
    default:
      return vscode.CompletionItemKind.Text;
  }
}

function toVscodeSymbolKind(lspKind) {
  switch (lspKind) {
    case 8:
      return vscode.SymbolKind.Field;
    case 12:
      return vscode.SymbolKind.Function;
    case 23:
      return vscode.SymbolKind.Struct;
    default:
      return vscode.SymbolKind.Variable;
  }
}

function toDocumentSymbols(items) {
  return (items || []).map((sym) => {
    const node = new vscode.DocumentSymbol(
      sym.name,
      sym.detail || "",
      toVscodeSymbolKind(sym.kind),
      toVscodeRange(sym.range),
      toVscodeRange(sym.selectionRange)
    );
    if (Array.isArray(sym.children) && sym.children.length > 0) {
      node.children = toDocumentSymbols(sym.children);
    }
    return node;
  });
}

let activeClient = null;

async function activate(context) {
  const cfg = vscode.workspace.getConfiguration("mora");
  if (!cfg.get("lsp.enabled", true)) {
    return;
  }

  const exe = cfg.get("executablePath", "mora");
  const output = vscode.window.createOutputChannel("Mora Language Server");
  const diags = vscode.languages.createDiagnosticCollection("mora");
  const client = new MoraLspClient(exe, output, diags);
  activeClient = client;

  context.subscriptions.push(output, diags);

  try {
    await client.start();
  } catch (err) {
    vscode.window.showWarningMessage(
      `Mora LSP failed to start ('${exe} lsp'): ${err.message}`
    );
    return;
  }

  context.subscriptions.push(
    vscode.workspace.onDidOpenTextDocument((doc) => {
      if (doc.languageId === "mora") {
        client.didOpen(doc);
      }
    }),
    vscode.workspace.onDidChangeTextDocument((ev) => {
      if (ev.document.languageId === "mora") {
        client.didChange(ev.document);
      }
    }),
    vscode.workspace.onDidSaveTextDocument((doc) => {
      if (doc.languageId === "mora") {
        client.didSave(doc);
      }
    }),
    vscode.workspace.onDidCloseTextDocument((doc) => {
      if (doc.languageId === "mora") {
        client.didClose(doc);
      }
    })
  );

  context.subscriptions.push(
    vscode.languages.registerHoverProvider("mora", {
      async provideHover(doc, pos) {
        const res = await client.request("textDocument/hover", {
          textDocument: { uri: doc.uri.toString() },
          position: toLspPos(pos),
        });
        if (!res || !res.contents) {
          return null;
        }
        const md = new vscode.MarkdownString(res.contents.value || String(res.contents));
        return new vscode.Hover(md);
      },
    }),
    vscode.languages.registerDefinitionProvider("mora", {
      async provideDefinition(doc, pos) {
        const res = await client.request("textDocument/definition", {
          textDocument: { uri: doc.uri.toString() },
          position: toLspPos(pos),
        });
        if (!res || !res.uri || !res.range) {
          return null;
        }
        return new vscode.Location(vscode.Uri.parse(res.uri), toVscodeRange(res.range));
      },
    }),
    vscode.languages.registerDocumentFormattingEditProvider("mora", {
      async provideDocumentFormattingEdits(doc) {
        const res = await client.request("textDocument/formatting", {
          textDocument: { uri: doc.uri.toString() },
          options: { tabSize: 4, insertSpaces: true },
        });
        if (!Array.isArray(res)) {
          return [];
        }
        return res.map((ed) => vscode.TextEdit.replace(toVscodeRange(ed.range), ed.newText));
      },
    }),
    vscode.languages.registerDocumentSymbolProvider("mora", {
      async provideDocumentSymbols(doc) {
        const res = await client.request("textDocument/documentSymbol", {
          textDocument: { uri: doc.uri.toString() },
        });
        return toDocumentSymbols(res);
      },
    }),
    vscode.languages.registerCompletionItemProvider(
      "mora",
      {
        async provideCompletionItems(doc, pos) {
          const res = await client.request("textDocument/completion", {
            textDocument: { uri: doc.uri.toString() },
            position: toLspPos(pos),
          });
          if (!Array.isArray(res)) {
            return [];
          }
          return res.map((it) => {
            const ci = new vscode.CompletionItem(
              it.label,
              toVscodeCompletionKind(it.kind)
            );
            if (it.detail) {
              ci.detail = it.detail;
            }
            return ci;
          });
        },
      },
      "."
    )
  );
}

async function deactivate() {
  if (activeClient) {
    await activeClient.stop();
    activeClient = null;
  }
}

module.exports = {
  activate,
  deactivate,
  MoraLspClient,
};

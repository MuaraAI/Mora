" Vim / Neovim syntax file for Mora (.mr)
if exists("b:current_syntax")
  finish
endif

syntax case match

syntax region moraCommentLine start="//" end="$" keepend
syntax region moraCommentBlock start="/\*" end="\*/"

syntax region moraString start=+"+ skip=+\\\\\|\\"+ end=+"+

syntax keyword moraKeyword if else while for in break continue return try catch spawn match select default
syntax keyword moraDecl fn extern schema enum impl import test let var

syntax keyword moraType f32 i64 bool str list map chan Option Result Task Request Response ProcResult ChildProc UnixListener UnixStream error Self

syntax match moraNamespace "\v<(llm|http|json|toml|fs|env|gguf|autograd|py|mcp|db|str|time|io|os|proc|unix|chan)>\ze\s*\."
syntax match moraBuiltin "\v<(rmsnorm|silu|rope|embed|cache_write|kv_attention|causal_attention|swiglu_ffn|zeros|ones|rand|relu|transpose|exp|log|sigmoid|tanh|softmax|argmax|sum|mean|mse_loss|cross_entropy|l2_norm|cosine_sim|topk|chan|timeout|assert|assert_eq|assert_near|print|len|str|int|float|append|join)>\ze\s*\("

syntax keyword moraBoolean true false
syntax keyword moraVariant Some None Ok Err
syntax keyword moraSelf self
syntax match moraNumber "\v<0[xX][0-9a-fA-F_]+>"
syntax match moraNumber "\v<0[oO][0-7_]+>"
syntax match moraNumber "\v<\d+(\.\d+)?([eE][+-]?\d+)?>"

syntax region moraTensorDims matchgroup=Delimiter start="\<f32\[" end="\]" contains=moraRuntimeDim,moraSymDim,moraNumber
syntax match moraRuntimeDim "\v\?[A-Za-z_][A-Za-z0-9_]*" contained
syntax match moraSymDim "\v<[A-Za-z_][A-Za-z0-9_]*>" contained

syntax match moraMatmul "@"

highlight default link moraCommentLine Comment
highlight default link moraCommentBlock Comment
highlight default link moraString String
highlight default link moraKeyword Keyword
highlight default link moraDecl Keyword
highlight default link moraType Type
highlight default link moraNamespace Identifier
highlight default link moraBuiltin Function
highlight default link moraBoolean Boolean
highlight default link moraVariant Constant
highlight default link moraSelf Special
highlight default link moraNumber Number
highlight default link moraRuntimeDim Special
highlight default link moraSymDim Constant
highlight default link moraMatmul Operator

let b:current_syntax = "mora"

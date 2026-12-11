# morac compatibility corpus

Executable cases that pin what the self-hosted `morac` compiler accepts and
rejects. Gate P0 runs this corpus with the compiler produced by the 3-stage
bootstrap, so a regression in either direction fails the lane.

- `pass/*.mr` must `check`. A first-line `// corpus-run: <stdout>` marker
  additionally requires the program to build and print that substring.
- `pass/*/main.mr` covers relative-import programs; helper files are not run
  directly.
- `unsupported/*.mr` must fail to `check`, and the first-line
  `// corpus-error: <stderr>` marker names the error substring that proves the
  failure is the intended explicit rejection, not a crash.

Run it against any morac binary:

```sh
./scripts/morac-corpus.sh /absolute/path/to/morac
```

`scripts/bootstrap-morac.sh` runs the same corpus, plus the raw-text training
fixture, with its Stage 3 compiler. Add a case when a compiler change alters
accepted syntax, a namespace surface, or a documented unsupported feature.

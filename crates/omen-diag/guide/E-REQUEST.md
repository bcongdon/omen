# E-REQUEST: the request itself is not acceptable

Unknown flag or guide name, incompatible schema, unsupported edition, or a command or
phase this build does not provide. No source span, since no model text is at fault.

```text
omen run model.omn                      missing --as-of
omen guide kyes                         no card of that name (try: keys)
omen test model.omn --as-of 2030-01-01  not available in this build
```

To repair:

- `omen guide` lists the commands, their flags and the topics.
- In JSON requests use `"abi":"omen/0"`, camelCase option names, `seed` as a decimal
  string and relative paths without `..`. Unknown fields are refused.
- The message shows the supported range for versions.

`run` and `test` are specified but do not exist in this build. `check` runs the full static
checker, `xray` prints a static graph, and `fmt` and `guide` work.

Trap: a successful `check` is static. Do not describe a model as run or tested when only
`check` succeeded.

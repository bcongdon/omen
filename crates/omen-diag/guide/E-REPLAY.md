# E-REPLAY: a replay token does not match

The token is malformed, or the engine, model, data, seed, draws or failure differ from
when it was recorded. The message names the first differing field. Replay never falls
back to a fresh run.

```text
omen test model.omn --replay om0_<base64url>
```

A token starts with `om0_` and records engine, model and data digests, as-of date, root,
site, stratum, policy, seed, world count, world, mode, outcome and trace digest.

To repair:

1. Restore the recorded model and engine version.
2. Pass the original snapshot with `--data`.
3. Copy the whole token without line breaks.

If you changed the model to fix the failure, the token is expected to be refused. Run
`omen test` again on the new model.

Traps:

- Editing a token by hand does not reproduce anything.
- "The new run passes" does not show the old failure is fixed. It may not have sampled
  the same case. Add that case as a check.
- Tokens contain no raw data but can reveal model structure. Treat them as sensitive.

# E-INTERNAL: the compiler or VM is broken

An internal invariant failed. This is a bug in Omen, not in your model. Processing stops
and the exit code is 3.

```text
error[E-INTERNAL] ...
exit 3
```

What to do:

1. Keep the diagnostic, including its context fields.
2. Note the command, flags, seed and engine version.
3. Reduce the model to a small synthetic file that still fails.
4. Report that file. Remove private names, values and data first.

To keep working, you may remove the construct that triggers it, but say that you did.

Traps:

- Do not trust partial output from the failed run.
- A rewrite that avoids the crash may model something different. Check it against a case
  you can calculate by hand.
- Changing the seed until the failure disappears does not make the result correct.

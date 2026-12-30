# W-STALE-FACT: a snapshot is older than its declared limit

`as-of` minus `synced_at` exceeds `max_age_days` x 86400 seconds. The run continues. The
diagnostic lists the affected reports and source IDs.

```json
{"hook":"model.Rates","schema":"List<Bool>","standing":"Fact",
 "source_uri":"urn:fixture:rates","synced_at":"2029-11-01T00:00:00Z",
 "max_age_days":7,"n":null,"value":[true,false]}
```

With `--as-of 2030-01-01` this entry is 61 days old.

To repair, export a fresh snapshot from the source and pass it with `--data`. If old data
is all there is, report the results together with its date.

Why the number may mislead: rates, prices and schedules drift, and a `Fact` label only
says the value was recorded, not that it still holds.

Traps:

- Editing `synced_at` or raising `max_age_days` without rechecking the source.
- Moving `--as-of` back changes what "now" means for every decision.
- Copying the values into `provide` removes the expiry and hides their age.

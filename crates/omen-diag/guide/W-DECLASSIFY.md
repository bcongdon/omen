# W-DECLASSIFY: a sensor publishes hidden state

A `measure` call turned something hidden into something an agent may act on.
That is sometimes exactly right: a harbor bulletin lists crane outages, a lab
returns a result. The compiler cannot check that the instrument exists, so it
names every place where the model relies on one.

```omn
sensor lab(infected: Bool) -> Bool because "clinic assay, weekly report" {
    Bernoulli(if infected {
        guess(0.95, "assay sensitivity")
    } else {
        guess(0.02, "false positives")
    })
}
fn infected() -> Bool { sample("infected", Bernoulli(guess(0.1, "prevalence")), latent) }
let report_day = date("2030-02-01");
fn result() -> Bool { measure(lab, "assay", infected(), report_day) }
```

The context gives the sensor, its rationale, the original epoch and the release.

Read the rationale. If a real instrument publishes this by that date, keep the
call. If not, delete it and let the decision work without the information.

Only the sensor's output becomes public. The hidden input keeps its own epoch.
A sensor may not read something that has not happened by the release date. That
is E-CLAIRVOYANCE.

# Omen

**A language for decisions under uncertainty that refuses to cheat.**

Write down what might be true, what you can choose and when you will know what. Omen simulates the
possible worlds, says which policy is best and by how much, and tells you what is worth finding
out first. Its type checker rejects the mistakes that make such models quietly wrong: a choice that
uses tomorrow's news, a number with no source, dollars added to shares, a scenario averaged away.

## An example

A used van is for sale. It may need a new gearbox, and a mechanic can take a look before Friday.
This is [`examples/used_van.omn`](examples/used_van.omn):

```omn
// Buy the van on Friday? A mechanic can look at it first.
let friday = date("2030-06-07");
let price = fact(6000.USD, "seller's listing");
let sound_value = guess(8000.USD, "similar vans nearby");
let repair = guess(5000.USD, "quote for a new gearbox");

fn faulty() -> Bool { believe("gearbox", Bernoulli(guess(0.3, "age and mileage"))) }
sensor inspection(faulty: Bool) -> Bool because "the mechanic drives it for ten minutes" {
    Bernoulli(if faulty { guess(0.9, "hit rate") } else { guess(0.1, "false alarms") })
}
fn warned() -> Bool { measure(inspection, "inspection", faulty(), friday) }

enum Deal { Buy, Walk }
policy Choose(warned: Bool) -> Deal {
    if warned { Walk } else { Buy }
}
fn profit() -> USD {
    match decide @ friday Choose(warned()) {
        Buy => sound_value - price - if faulty() { repair } else { 0.USD },
        Walk => 0.USD
    }
}
report van = compare_actions(EU, Choose, profit());
```

```text
$ omen run examples/used_van.omn --as-of 2030-06-01
omen run  as of 2030-06-01  seed 0  10,000 worlds  model 2404d169

used_van.van
  Best: Walk if true else Buy, beats always Buy by 670.9 USD (win 27.1%)
  Worth learning first: faulty (worth about 240.2 USD)
  Flips to always Walk if sound_value goes below about 6,300 USD
```

So walk away if the mechanic warns you (`true` is a warning), and buy otherwise. Even after the
inspection, being certain about the gearbox would be worth another $240 or so. The rest of the output
has the distribution of every policy, paired differences and the source of each number. Omen also
warns that `inspection` is what makes hidden state public, so that a reader can question it.

### It will not let you peek

Suppose the policy looked at the gearbox itself instead of the mechanic's verdict:
`Choose(faulty())`. Nobody can know that on Friday, and a plain simulation would happily report a
profit that no buyer could earn. Omen refuses to run it:

```text
error[E-CLAIRVOYANCE] used_van.omn:18:34
18 |     match decide @ friday Choose(faulty()) {
   |                                  ^^^^^^^^ hidden
`Choose` must choose at 2030-06-07, but its view comes later. Nothing makes it public.
See: used_van.omn:7:23 depends on `gearbox`
Help: If the choice can wait, move its date.
      Otherwise pass something known by then: a public draw, or a `measure` of the hidden value.
      It could be `warned()`, which fits and adds no error.
Guide: omen guide E-CLAIRVOYANCE
```

The suggestion was not guessed. The checker wrote each candidate into the program and checked the
whole of it again.

### Ask what fits

Write `?` where you are not sure what belongs. `Choose(?)` gives:

```text
error[E-TYPE] used_van.omn:18:34
18 |     match decide @ friday Choose(?) {
   |                                  ^ still to be written
This hole needs `Bool`, public by 2030-06-07.
Help: It could be `warned()`, which fits and adds no error.
Guide: omen guide E-TYPE
```

The same facts are in the JSON output, for editors and agents.

## What the checker tracks

- **When.** Every value has a date on which it happened and a date on which it became public.
  Hidden state reaches a decision only through a declared `sensor`.
- **Where from.** Numbers are a `fact`, `guess`, `calibrated` value or `preference`, each with its
  source. Results carry the sources they rest on.
- **Units.** `USD`, `Share`, `USD/Share`, `Days`, `1/Year` and refinements such as `Prob`.
- **Effects.** Draws are keyed, so candidates face the same luck. A `scenario` has no probability
  and must be reported per scenario or given a robust rule or a sourced prior.
- **Resources.** A `linear struct` such as a tax lot is used exactly once.

Decisions run under `CDT`, `EDT` or `FDT` with `EU`, `CVaR`, `Maximin`, `MinimaxRegret` or
`EAdmissible`. `check exact` enumerates finite models in rational arithmetic. For one seed, sampled
runs give the same bytes natively, in WebAssembly and on any number of threads.

## Try it

You need Rust 1.88 or later.

```sh
cargo install --path crates/omen-cli
omen run examples/used_van.omn --as-of 2030-06-01
omen test tests/decision-theory/01_newcomb.omn
omen xray tests/corpus/power_contract_composed.omn
omen guide                     # the whole language, offline
omen guide E-CLAIRVOYANCE      # one card per error code
```

`omen check`, `run`, `test`, `xray` and `fmt` take `--format json` with a published schema. Models can
read data from the host: see [HOST_ABI.md](docs/spec/HOST_ABI.md). [`ui/`](ui/README.md) is an explorer
that runs the engine in the browser.

More programs: [`tests/decision-theory`](tests/decision-theory) has eight classic problems with
exact answers, and [`tests/corpus`](tests/corpus) has three larger models.

## Specifications

- [GRAMMAR.md](docs/spec/GRAMMAR.md), [CORE_CALCULUS.md](docs/spec/CORE_CALCULUS.md),
  [STOCHASTIC_SEMANTICS.md](docs/spec/STOCHASTIC_SEMANTICS.md),
  [DIAGNOSTICS.md](docs/spec/DIAGNOSTICS.md), [HOST_ABI.md](docs/spec/HOST_ABI.md)
- [Decision records](docs/adr). [ADR 0007](docs/adr/0007-m3-runtime-contracts.md) lists what the
  engine does not do yet. [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) lists what is undecided.
- [skills/omen/SKILL.md](skills/omen/SKILL.md) teaches agents to write models.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo check --target wasm32-unknown-unknown -p omen-wasm
```

[AGENTS.md](AGENTS.md) maps the crates. `omen-testgen` writes random programs and compares the
engine with a second, deliberately simple interpreter. `fuzz/` holds the `cargo fuzz` targets.

MIT licensed.

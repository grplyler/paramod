# Contributing to paramod

Thank you for helping make paramod better!

## Before you start

**Discuss features before you write code for them.** Open a [GitHub issue](https://github.com/grplyler/paramod/issues) that describes the problem, and wait for a maintainer to confirm the direction. This matters most for changes to the Pmod language, because every model file depends on it.

Small bug fixes and docs fixes can go straight to a pull request.

### Things we will (probably) not merge

- Changes to the Pmod language without prior discussion
- Features whose complexity outweighs their benefit for the number of people who would use them
- Giant refactorings
- Non-trivial changes without tests
- Style-only code changes, including reformatting files you aren't otherwise changing
- LLM-generated work the author doesn't understand

### We love PRs that...

- Fix bugs, especially with steps or a `.pmod` file that reproduces them
- Fix or extend the docs and examples
- Get paramod running on Linux or Windows
- Take on an item from "What still needs to be done" in the [README](README.md), after a quick issue to agree on the approach

## AI policy

Much of paramod was built with AI agents, and you are welcome to use them too. We expect a human in the loop who understands the work.

- An agent may write code and open a draft pull request. Mark it ready for review once you have read the result and can answer for it.
- Answer reviewers yourself. Don't paste review comments into an LLM and post its answers back.
- Write issues and PR descriptions in your own words. If part of an LLM chat is useful context, quote it, say it is AI-generated, and add why it matters.
- If you use an LLM to translate, include your original text as well.

## Setting up

You need macOS, Xcode command line tools and [rustup](https://rustup.rs). The pinned Rust toolchain installs itself on the first build.

```sh
./run.sh                                # open the app
./run.sh pm check examples/gear.pmod    # check a model without the app
cargo test -p pm-lang                   # test one crate
cargo test --workspace                  # test everything
```

`./run.sh selftest` drives the real app window with synthetic input and saves screenshots to `out/selftest`. It takes several minutes, and the window needs to stay visible.

[Architecture](docs/architecture.md) shows how the crates fit together.

## Sending changes

Run the app or the `pm` command on a model that exercises your change before you open a PR.

- Review your own work first, including any AI-assisted code.
- Keep each PR about one thing.
- Add tests for changes in behavior.
- Attach screenshots or a video for visual changes.
- Update [`docs/lang.md`](docs/lang.md) when you change the Pmod language.

### Pull request titles

Start with the kind of change and the crate it centers on, then a short description with no trailing period:

- `feat(pm-app): light and dark themes`
- `fix(pm-brep): reuse cached solids in STEP export`
- `docs: explain section views`

### Writing for maintainers

Start with the problem, then say what the change does about it. Use plain words and the real names of types, functions and crates. State limits plainly: what doesn't work yet, and on which platform.

Opening a PR does not guarantee a merge. We may decline a change that doesn't fit paramod's direction, even after you've put work into it. Agreeing on it in an issue first gives your PR the best chance.

## License

paramod is licensed under the [Apache License 2.0](LICENSE). Unless you say otherwise, anything you submit for inclusion is under the same license.

---

Adapted from [GPUI's contributing guide](https://github.com/zed-industries/gpui/blob/main/CONTRIBUTING.md). Its AI policy was in turn adapted from [ripgrep's](https://github.com/BurntSushi/ripgrep/blob/f0cec341ab95c25c691ad3d5754d4bd9eedde21f/AI_POLICY.md).

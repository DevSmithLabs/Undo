## What this changes

<!-- What does this pull request do, and why? Link the issue if there is one. -->

## How I tested it

<!-- What did you run, and what did you check by hand? -->

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass
- [ ] `zsh tests/shell/run.zsh`, `zsh tests/shell/e2e.zsh` and `zsh tests/install/run.zsh` pass
- [ ] For a bug fix: I added a test that fails without this change

## Safety

- [ ] The user's `rm`, `mv` or `cp` still runs unchanged, with its own exit code, even if Putback fails
- [ ] Newer files are never overwritten
- [ ] The README only claims what is built and tested
- [ ] If this changes the [shared agreement](https://github.com/DevSmithLabs/putback/blob/main/mannietech.md#shared-agreement), both maintainers have approved

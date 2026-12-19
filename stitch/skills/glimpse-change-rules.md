# Glimpse change rules

Use for every Glimpse code patch.

- One change per PR. It moves one row of the north-star table or fixes one robustness rule.
- Check command: `sh check.sh` (Mac only). CI runs fmt, clippy and the Linux builds; keep them green.
- No code comments, except a license header, a public API doc comment, a tool directive, or a note on behavior that an outside dependency forces.
- Write PR text and commit messages in ASD-STE100: short sentences, active voice, plain words, key points first.
- Keep the backend boundary: only `src/hvf.rs` and `src/main.rs` call Hypervisor.framework.
- No real names, emails, keys, amounts or customer data in code, cases, PRs or commits. Use seeded test data.
- Do not add services, dependencies or files outside the scope in `glimpse-north-star` unless the PR removes more than it adds.

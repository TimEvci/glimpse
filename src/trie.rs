use super::*;

struct Leaf {
    case: usize,
    branch: String,
    lines: Vec<String>,
    needles: Vec<String>,
    frames: PathBuf,
    cost: u64,
}

struct Node {
    lines: Vec<String>,
    children: Vec<usize>,
    ends: Vec<usize>,
    leaves: Vec<usize>,
    cost: u64,
}

struct Tree {
    leaves: Vec<Leaf>,
    nodes: Vec<Node>,
}

static HOLDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STATUS_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

fn write_byte(fd: i32, b: u8) {
    loop {
        match unsafe { os::write(fd, (&b as *const u8).cast(), 1) } {
            1 => break,
            -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
            _ => break,
        }
    }
}

fn fork_child(
    children: &mut Vec<(i32, i32)>,
    body: impl FnOnce() -> !,
) -> Result<(), std::io::Error> {
    let mut fds = [0i32; 2];
    if unsafe { os::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let pid = unsafe { os::fork() };
    if pid < 0 {
        let err = std::io::Error::last_os_error();
        unsafe {
            os::close(fds[0]);
            os::close(fds[1]);
        }
        return Err(err);
    }
    if pid == 0 {
        unsafe { os::close(fds[0]) };
        for &(_, rfd) in children.iter() {
            unsafe { os::close(rfd) };
        }
        STATUS_FD.store(fds[1], std::sync::atomic::Ordering::SeqCst);
        body();
    }
    unsafe { os::close(fds[1]) };
    children.push((pid, fds[0]));
    Ok(())
}

struct Tokens(i32, i32);

impl Drop for Tokens {
    fn drop(&mut self) {
        unsafe {
            os::close(self.0);
            os::close(self.1);
        }
    }
}

impl Tokens {
    fn new(n: usize) -> Tokens {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { os::pipe(fds.as_mut_ptr()) }, 0, "pipe");
        let t = Tokens(fds[0], fds[1]);
        for _ in 0..n {
            t.release();
        }
        t
    }
    fn acquire(&self) {
        let mut b = 0u8;
        loop {
            match unsafe { os::read(self.0, (&mut b as *mut u8).cast(), 1) } {
                1 => break,
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                }
                n => panic!(
                    "job token read returned {n}: {}",
                    std::io::Error::last_os_error()
                ),
            }
        }
        HOLDING.store(true, std::sync::atomic::Ordering::SeqCst);
        let fd = STATUS_FD.load(std::sync::atomic::Ordering::SeqCst);
        if fd >= 0 {
            write_byte(fd, b'a');
        }
    }
    fn release(&self) {
        HOLDING.store(false, std::sync::atomic::Ordering::SeqCst);
        let b = 0u8;
        loop {
            match unsafe { os::write(self.1, (&b as *const u8).cast(), 1) } {
                1 => break,
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                }
                n => panic!(
                    "job token write returned {n}: {}",
                    std::io::Error::last_os_error()
                ),
            }
        }
        let fd = STATUS_FD.swap(-1, std::sync::atomic::Ordering::SeqCst);
        if fd >= 0 {
            write_byte(fd, b'r');
            unsafe { os::close(fd) };
        }
    }
    fn wait(&self, children: Vec<(i32, i32)>) {
        for (pid, status_r) in children {
            let mut status = 0;
            while unsafe { os::waitpid(pid, &mut status, 0) } == -1
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
            }
            let mut buf = [0u8; 2];
            let mut n = 0;
            while n < buf.len() {
                match unsafe { os::read(status_r, buf[n..].as_mut_ptr().cast(), buf.len() - n) } {
                    0 => break,
                    k if k > 0 => n += k as usize,
                    -1 if std::io::Error::last_os_error().kind()
                        == std::io::ErrorKind::Interrupted => {}
                    _ => break,
                }
            }
            unsafe { os::close(status_r) };
            if n == 1 {
                let signal = status & 0x7f;
                if signal != 0 && signal != 0x7f {
                    eprintln!(
                        "trie: process {pid} died by signal {signal}; its job token is returned"
                    );
                } else {
                    let code = (status >> 8) & 0xff;
                    eprintln!(
                        "trie: process {pid} exited with {code} without releasing its job token; token returned"
                    );
                }
                self.release();
            }
        }
    }
}

fn leaf_frames(stem: &str, branch: &str, forked: bool) -> PathBuf {
    let dir = PathBuf::from("target/case-frames").join(stem);
    if forked { dir.join(branch) } else { dir }
}

fn build_tree(files: &[String], cases: &[&case::Case]) -> (Tree, Vec<(String, usize)>) {
    let mut worlds: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    let mut leaves = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let stem = Path::new(&files[i])
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let forked = !c.forks.is_empty();
        for (branch, lines) in c.branch_lines() {
            worlds
                .entry(c.snapshot.clone())
                .or_default()
                .push(leaves.len());
            leaves.push(Leaf {
                case: i,
                needles: c.memory_needles(&branch),
                frames: leaf_frames(&stem, &branch, forked),
                branch,
                cost: cost(&lines),
                lines,
            });
        }
    }
    let mut nodes = Vec::new();
    let roots: Vec<(String, usize)> = worlds
        .into_iter()
        .map(|(w, ids)| (w, build(&mut nodes, &leaves, ids, 0)))
        .collect();
    (Tree { leaves, nodes }, roots)
}

fn cost(lines: &[String]) -> u64 {
    lines
        .iter()
        .map(|l| {
            l.strip_prefix("advance ")
                .or_else(|| l.strip_prefix("warp "))
                .and_then(|ms| ms.parse().ok())
                .unwrap_or(0)
                + 500
        })
        .sum()
}

fn build(nodes: &mut Vec<Node>, leaves: &[Leaf], ids: Vec<usize>, depth: usize) -> usize {
    let first = &leaves[ids[0]].lines;
    let mut end = depth;
    while ids
        .iter()
        .all(|&i| leaves[i].lines.len() > end && leaves[i].lines[end] == first[end])
    {
        end += 1;
    }
    let ends: Vec<usize> = ids
        .iter()
        .copied()
        .filter(|&i| leaves[i].lines.len() == end)
        .collect();
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for &i in ids.iter().filter(|&&i| leaves[i].lines.len() > end) {
        let line = &leaves[i].lines[end];
        match groups.iter_mut().find(|(l, _)| l == line) {
            Some((_, g)) => g.push(i),
            None => groups.push((line.clone(), vec![i])),
        }
    }
    let at = nodes.len();
    nodes.push(Node {
        lines: first[depth..end].to_vec(),
        children: Vec::new(),
        ends,
        leaves: ids.clone(),
        cost: ids.iter().map(|&i| leaves[i].cost).max().unwrap_or(0),
    });
    let mut children: Vec<usize> = groups
        .into_iter()
        .map(|(_, g)| build(nodes, leaves, g, end))
        .collect();
    children.sort_by_key(|&c| std::cmp::Reverse(nodes[c].cost));
    nodes[at].children = children;
    at
}

fn write_leaf(
    vm: &Vm<Platform>,
    t: &Tree,
    leaf: usize,
    result: Result<&'static str, String>,
    out: &Path,
) {
    let l = &t.leaves[leaf];
    let b = branch_of(vm, result, &l.lines, &l.needles, vm.stats.host_ms);
    let mut text = format!(
        "exits {}\nwakes {}\nguest_ms {}\nhost_ms {}\n",
        b.exits, b.wakes, b.guest_ms, b.host_ms
    );
    for e in &b.errors {
        text.push_str(&format!("error {}\n", e.replace('\n', " ")));
    }
    for (k, v) in &b.obs {
        text.push_str(&format!("obs {k} {v}\n"));
    }
    for c in &b.console {
        text.push_str(&format!("console {}\n", c.replace('\n', " ")));
    }
    for (needle, n) in &b.memory_hits {
        text.push_str(&format!("mem {n}\t{}\n", needle.replace('\n', " ")));
    }
    std::fs::write(out.join(format!("{leaf}.txt")), text).expect("write leaf result");
}

fn read_leaf(path: &Path) -> Branch {
    let mut b = Branch {
        obs: Default::default(),
        console: Vec::new(),
        errors: Vec::new(),
        exits: 0,
        wakes: 0,
        guest_ms: 0.0,
        host_ms: 0.0,
        memory_hits: Default::default(),
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        b.errors.push("the branch did not report a result".into());
        return b;
    };
    for line in text.lines() {
        let (k, v) = line.split_once(' ').unwrap_or((line, ""));
        match k {
            "exits" => b.exits = v.parse().unwrap_or(0),
            "wakes" => b.wakes = v.parse().unwrap_or(0),
            "guest_ms" => b.guest_ms = v.parse().unwrap_or(0.0),
            "host_ms" => b.host_ms = v.parse().unwrap_or(0.0),
            "error" => b.errors.push(v.to_string()),
            "console" => b.console.push(v.to_string()),
            "obs" => {
                let (k, v) = v.split_once(' ').unwrap_or((v, ""));
                b.obs.insert(k.to_string(), v.to_string());
            }
            "mem" => {
                let (n, needle) = v.split_once('\t').unwrap_or(("0", v));
                b.memory_hits
                    .insert(needle.to_string(), n.parse().unwrap_or(0));
            }
            _ => {}
        }
    }
    b
}

struct Run<'a> {
    tree: &'a Tree,
    tokens: &'a Tokens,
    out: &'a Path,
}

fn child(r: &Run, body: impl FnOnce()) -> ! {
    r.tokens.acquire();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    if HOLDING.load(std::sync::atomic::Ordering::SeqCst) {
        r.tokens.release();
    }
    let _ = std::io::stdout().flush();
    unsafe { os::_exit(0) }
}

fn walk(vm: &mut Vm<Platform>, r: &Run, n: usize) {
    let node = &r.tree.nodes[n];
    vm.frames = r.tree.leaves[node.leaves[0]].frames.clone();
    vm.commands = node.lines.iter().map(|l| (ACTION, l.clone())).collect();
    vm.pause_at_end = true;
    vm.paused = false;
    let t0 = Instant::now();
    let result = vm.run();
    vm.stats.host_ms += t0.elapsed().as_secs_f64() * 1e3;
    let stopped = match &result {
        Ok("paused") => {
            vm.stats.exits -= 1;
            None
        }
        Ok(why) => Some(format!("the guest stopped: {why}")),
        Err(e) => Some(e.clone()),
    };
    for &leaf in &node.ends {
        write_leaf(vm, r.tree, leaf, stopped.clone().map_or(Ok(""), Err), r.out);
    }
    if let Some(why) = stopped {
        for &leaf in node.leaves.iter().filter(|l| !node.ends.contains(l)) {
            write_leaf(vm, r.tree, leaf, Err(why.clone()), r.out);
        }
        return;
    }
    match node.children.as_slice() {
        [] => {}
        [only] => walk(vm, r, *only),
        children => {
            let state = vm.cpu_state();
            vm.cpu.unmap_ram(RAM_BASE, ram_size());
            vm.cpu.destroy();
            r.tokens.release();
            let _ = std::io::stdout().flush();
            let mut pids = Vec::new();
            for &c in children {
                if let Err(e) = fork_child(&mut pids, || {
                    child(r, || {
                        vm.cpu = Platform::new();
                        vm.cpu.map_ram(vm.ram, RAM_BASE, ram_size());
                        vm.set_cpu_state(&state);
                        walk(vm, r, c)
                    })
                }) {
                    eprintln!("trie: fork failed: {e}");
                    break;
                }
            }
            r.tokens.wait(pids);
        }
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let mut jobs = 10;
    let mut files = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--jobs" {
            jobs = it.next().and_then(|n| n.parse().ok()).unwrap_or(jobs);
        } else {
            files.push(a.clone());
        }
    }
    if jobs == 0 {
        println!("--jobs must be at least 1");
        return ExitCode::from(2);
    }
    let start = Instant::now();
    let mut cases = Vec::new();
    let mut invalid = 0;
    let mut kept = Vec::new();
    for f in &files {
        match load_case(f) {
            Err(e) => {
                println!("INVALID  {f}\n        {}", e.replace('\n', "\n        "));
                invalid += 1;
            }
            Ok((c, h)) => match world_hash(f, &c) {
                Err((e, _)) => {
                    println!("FAIL  {f}\n        {e}");
                    invalid += 1;
                }
                Ok(w) => {
                    cases.push((c, h, w));
                    kept.push(f.clone());
                }
            },
        }
    }
    let files = kept;
    for f in &files {
        let stem = Path::new(f)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let _ = std::fs::remove_dir_all(PathBuf::from("target/case-frames").join(&stem));
    }
    let case_refs: Vec<&case::Case> = cases.iter().map(|(c, _, _)| c).collect();
    let (tree, roots) = build_tree(&files, &case_refs);
    let total_lines: usize = tree.leaves.iter().map(|l| l.lines.len()).sum();
    let trie_lines: usize = tree.nodes.iter().map(|n| n.lines.len()).sum();
    let out = PathBuf::from("target/trie-results").join(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("results dir");
    let tokens = Tokens::new(jobs);
    let run = Run {
        tree: &tree,
        tokens: &tokens,
        out: &out,
    };
    let _ = std::io::stdout().flush();
    let mut pids = Vec::new();
    for (world, root) in &roots {
        fork_child(&mut pids, || {
            child(&run, || {
                let dir = PathBuf::from(world);
                let (cpu, gic) = read_state(&dir);
                use_snapshot_ram(&dir);
                let mut vm = Vm::<Platform>::new(
                    map_snapshot(&dir),
                    parse_clock(&std::env::var("GLIMPSE_CLOCK").unwrap_or_else(|_| "jump".into())),
                    start,
                );
                vm.quiet = std::env::var_os("GLIMPSE_GUEST_LOG").is_none();
                vm.set_cpu_state(&cpu);
                vm.gic = gic;
                walk(&mut vm, &run, *root)
            })
        })
        .expect("fork failed");
    }
    tokens.wait(pids);
    let reported = std::fs::read_dir(&out).map(|d| d.count()).unwrap_or(0);
    let _ = std::fs::create_dir_all("target/case-logs");
    let mut passed = 0;
    for (i, (c, case_hash, world_hash)) in cases.iter().enumerate() {
        let branches: Vec<(String, Branch)> = (0..tree.leaves.len())
            .filter(|&l| tree.leaves[l].case == i)
            .map(|l| {
                (
                    tree.leaves[l].branch.clone(),
                    read_leaf(&out.join(format!("{l}.txt"))),
                )
            })
            .collect();
        let (report, pass) = case_report(c, case_hash, world_hash, &branches);
        let stem = Path::new(&files[i])
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let _ = std::fs::write(
            PathBuf::from("target/case-logs").join(format!("{stem}.log")),
            &report,
        );
        let guest_s: f64 = branches.iter().map(|(_, b)| b.guest_ms).sum::<f64>() / 1e3;
        println!(
            "{}  guest {guest_s:>7.2} s  {}",
            if pass { "pass" } else { "FAIL" },
            files[i]
        );
        if pass {
            passed += 1;
        } else {
            for line in report
                .lines()
                .filter(|l| l.starts_with("  error") || l.starts_with("FAIL"))
            {
                println!("        {}", line.trim_start());
            }
        }
    }
    println!(
        "{passed} of {} passed, wall {:.2} s, {jobs} at a time; trie ran {trie_lines} of {total_lines} lines in {} nodes, {} leaves reported",
        cases.len() + invalid,
        start.elapsed().as_secs_f64(),
        tree.nodes.len(),
        reported
    );
    let _ = std::fs::remove_dir_all(&out);
    if passed == cases.len() + invalid {
        ExitCode::SUCCESS
    } else if invalid > 0 && passed == cases.len() {
        ExitCode::from(2)
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forked_branches_get_isolated_frame_dirs() {
        let json = json::Json::parse(
            r#"{
                "case": "double-click",
                "world": { "snapshot": "target/snap-warm", "base": "http://127.0.0.1:3100" },
                "actions": [{ "do": "navigate", "url": "/pay" }],
                "forks": {
                    "once": [{ "do": "shot", "name": "final" }],
                    "twice": [{ "do": "advance", "ms": 100 }, { "do": "shot", "name": "final" }]
                }
            }"#,
        )
        .expect("valid JSON");
        let c = case::Case::from_json(&json).expect("valid case");
        let files = vec!["cases/pay-double-click.json".to_string()];
        let (tree, roots) = build_tree(&files, &[&c]);
        assert_eq!(roots.len(), 1);
        let root = &tree.nodes[roots[0].1];
        assert_eq!(root.children.len(), 2);
        let frame_dirs: Vec<&PathBuf> = root
            .children
            .iter()
            .map(|&child| &tree.leaves[tree.nodes[child].leaves[0]].frames)
            .collect();
        assert_ne!(frame_dirs[0], frame_dirs[1]);
        assert!(frame_dirs.contains(&&PathBuf::from("target/case-frames/pay-double-click/once")));
        assert!(frame_dirs.contains(&&PathBuf::from("target/case-frames/pay-double-click/twice")));
    }

    #[test]
    fn warp_line_counts_toward_trie_cost() {
        let warp_lines = vec!["warp 7200000".to_string()];
        let advance_lines = vec!["advance 7200000".to_string()];
        assert_eq!(cost(&warp_lines), 7_200_500);
        assert_eq!(cost(&warp_lines), cost(&advance_lines));

        let plain = json::Json::parse(
            r#"{
                "case": "plain",
                "world": { "snapshot": "target/snap-warm", "base": "http://127.0.0.1:3100" },
                "actions": [
                    { "do": "navigate", "url": "/dashboard" },
                    { "do": "shot", "name": "a" },
                    { "do": "shot", "name": "b" }
                ]
            }"#,
        )
        .expect("valid JSON");
        let warped = json::Json::parse(
            r#"{
                "case": "relative-time",
                "world": { "snapshot": "target/snap-warm", "base": "http://127.0.0.1:3100" },
                "actions": [
                    { "do": "navigate", "url": "/dashboard" },
                    { "do": "warp", "ms": 7200000 }
                ]
            }"#,
        )
        .expect("valid JSON");
        let c0 = case::Case::from_json(&plain).expect("valid case");
        let c1 = case::Case::from_json(&warped).expect("valid case");
        let files = vec![
            "cases/plain.json".to_string(),
            "cases/relative-time.json".to_string(),
        ];
        let (tree, roots) = build_tree(&files, &[&c0, &c1]);
        assert_eq!(roots.len(), 1);
        let root = &tree.nodes[roots[0].1];
        assert_eq!(root.children.len(), 2);
        let first_leaf = tree.nodes[root.children[0]].leaves[0];
        assert_eq!(tree.leaves[first_leaf].case, 1);
    }

    #[test]
    fn single_branch_uses_case_frame_dir() {
        let json = json::Json::parse(
            r#"{
                "case": "dashboard",
                "world": { "snapshot": "target/snap-warm", "base": "http://127.0.0.1:3100" },
                "actions": [{ "do": "navigate", "url": "/dashboard" }, { "do": "save", "name": "final" }]
            }"#,
        )
        .expect("valid JSON");
        let c = case::Case::from_json(&json).expect("valid case");
        let files = vec!["cases/dashboard-desktop-light.json".to_string()];
        let (tree, roots) = build_tree(&files, &[&c]);
        assert_eq!(roots.len(), 1);
        assert_eq!(tree.leaves.len(), 1);
        assert_eq!(
            tree.leaves[0].frames,
            PathBuf::from("target/case-frames/dashboard-desktop-light")
        );
    }

    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    #[cfg(target_os = "macos")]
    type Nfds = u32;
    #[cfg(not(target_os = "macos"))]
    type Nfds = u64;

    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: Nfds, timeout: i32) -> i32;
    }

    fn available_tokens(tokens: &Tokens) -> usize {
        let mut count = 0;
        loop {
            let mut pfd = PollFd {
                fd: tokens.0,
                events: 1,
                revents: 0,
            };
            if unsafe { poll(&mut pfd, 1, 0) } <= 0 || (pfd.revents & 1) == 0 {
                break;
            }
            tokens.acquire();
            count += 1;
        }
        for _ in 0..count {
            tokens.release();
        }
        count
    }

    #[test]
    fn non_signal_exit_returns_token() {
        let tokens = Tokens::new(2);
        let mut children = Vec::new();
        fork_child(&mut children, || {
            tokens.acquire();
            unsafe { os::_exit(1) }
        })
        .expect("fork");
        tokens.wait(children);
        assert_eq!(available_tokens(&tokens), 2);
    }

    #[test]
    fn sigkill_after_release_does_not_inflate_pool() {
        let tokens = Tokens::new(2);
        let mut children = Vec::new();
        fork_child(&mut children, || {
            tokens.acquire();
            tokens.release();
            unsafe { os::kill(std::process::id() as i32, 9) };
            unsafe { os::_exit(1) }
        })
        .expect("fork");
        tokens.wait(children);
        assert_eq!(available_tokens(&tokens), 2);
    }

    #[test]
    fn sigkill_before_acquire_does_not_inflate_pool() {
        let tokens = Tokens::new(1);
        tokens.acquire();
        let mut children = Vec::new();
        fork_child(&mut children, || {
            unsafe { os::kill(std::process::id() as i32, 9) };
            unsafe { os::_exit(1) }
        })
        .expect("fork");
        tokens.wait(children);
        tokens.release();
        assert_eq!(available_tokens(&tokens), 1);
    }
}

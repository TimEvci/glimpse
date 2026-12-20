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

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(target_os = "macos")]
type Nfds = u32;
#[cfg(not(target_os = "macos"))]
type Nfds = usize;

#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0x0800;

const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
const POLLIN: i16 = 0x0001;
const WNOHANG: i32 = 1;

unsafe extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    fn poll(fds: *mut PollFd, nfds: Nfds, timeout: i32) -> i32;
    fn close(fd: i32) -> i32;
}

static HOLDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Tokens(i32, i32);

impl Drop for Tokens {
    fn drop(&mut self) {
        unsafe {
            close(self.0);
            close(self.1);
        }
    }
}

impl Tokens {
    fn new(n: usize) -> Tokens {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { os::pipe(fds.as_mut_ptr()) }, 0, "pipe");
        let flags = unsafe { fcntl(fds[0], F_GETFL) };
        assert!(flags >= 0, "fcntl F_GETFL");
        assert_eq!(
            unsafe { fcntl(fds[0], F_SETFL, flags | O_NONBLOCK) },
            0,
            "fcntl F_SETFL"
        );
        let t = Tokens(fds[0], fds[1]);
        for _ in 0..n {
            t.put();
        }
        t
    }
    fn put(&self) {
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
    }
    fn reap_ready(&self, pids: &mut Vec<i32>) -> bool {
        let mut returned = false;
        let mut i = 0;
        while i < pids.len() {
            let pid = pids[i];
            let mut status = 0;
            let r = loop {
                let r = unsafe { os::waitpid(pid, &mut status, WNOHANG) };
                if r == -1
                    && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                {
                    continue;
                }
                break r;
            };
            if r == pid {
                pids.swap_remove(i);
                let signal = status & 0x7f;
                if signal != 0 && signal != 0x7f {
                    eprintln!(
                        "trie: process {pid} died by signal {signal}; its job token is returned"
                    );
                    self.put();
                    returned = true;
                }
            } else {
                i += 1;
            }
        }
        returned
    }
    fn take(&self, pids: &mut Vec<i32>) {
        let mut b = 0u8;
        loop {
            match unsafe { os::read(self.0, (&mut b as *mut u8).cast(), 1) } {
                1 => break,
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                }
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock => {
                    if !pids.is_empty() && self.reap_ready(pids) {
                        continue;
                    }
                    let mut pfd = PollFd {
                        fd: self.0,
                        events: POLLIN,
                        revents: 0,
                    };
                    let timeout = if pids.is_empty() { -1 } else { 20 };
                    let r = unsafe { poll(&mut pfd, 1, timeout) };
                    if r == -1
                        && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                    {
                        panic!("job token poll failed: {}", std::io::Error::last_os_error());
                    }
                }
                n => panic!(
                    "job token read returned {n}: {}",
                    std::io::Error::last_os_error()
                ),
            }
        }
    }
    fn acquire(&self, pids: &mut Vec<i32>) {
        self.take(pids);
        HOLDING.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    fn release(&self) {
        HOLDING.store(false, std::sync::atomic::Ordering::SeqCst);
        self.put();
    }
    fn wait(&self, pids: Vec<i32>) {
        for pid in pids {
            let mut status = 0;
            while unsafe { os::waitpid(pid, &mut status, 0) } == -1
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
            }
            let signal = status & 0x7f;
            if signal != 0 && signal != 0x7f {
                eprintln!("trie: process {pid} died by signal {signal}; its job token is returned");
                self.put();
            }
        }
    }
    #[cfg(test)]
    fn drain_count(&self) -> usize {
        let mut count = 0;
        let mut b = 0u8;
        loop {
            match unsafe { os::read(self.0, (&mut b as *mut u8).cast(), 1) } {
                1 => count += 1,
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {
                }
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock => {
                    break;
                }
                n => panic!("drain_count read returned {n}"),
            }
        }
        count
    }
}

fn cost(lines: &[String]) -> u64 {
    lines
        .iter()
        .map(|l| {
            l.strip_prefix("advance ")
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

fn child(tokens: &Tokens, body: impl FnOnce()) -> ! {
    HOLDING.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    if HOLDING.load(std::sync::atomic::Ordering::SeqCst) {
        tokens.release();
    }
    let _ = std::io::stdout().flush();
    unsafe { os::_exit(0) }
}

fn fork_branch(tokens: &Tokens, children: &[usize], mut run_child: impl FnMut(usize)) {
    let Some((&last, init)) = children.split_last() else {
        return;
    };
    let mut pids = Vec::with_capacity(init.len());
    for &c in init {
        tokens.take(&mut pids);
        let _ = std::io::stdout().flush();
        let pid = unsafe { os::fork() };
        if pid < 0 {
            tokens.put();
            eprintln!("trie: fork failed: {}", std::io::Error::last_os_error());
            break;
        }
        if pid == 0 {
            child(tokens, || run_child(c));
        }
        pids.push(pid);
    }
    tokens.acquire(&mut pids);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_child(last)));
    if HOLDING.load(std::sync::atomic::Ordering::SeqCst) {
        tokens.release();
    }
    tokens.wait(pids);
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
            fork_branch(r.tokens, children, |c| {
                vm.cpu = Platform::new();
                vm.cpu.map_ram(vm.ram, RAM_BASE, ram_size());
                vm.set_cpu_state(&state);
                walk(vm, r, c)
            });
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
    let mut worlds: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    let mut leaves = Vec::new();
    for (i, (c, _, _)) in cases.iter().enumerate() {
        let stem = Path::new(&files[i])
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let frames = PathBuf::from("target/case-frames").join(&stem);
        let _ = std::fs::remove_dir_all(&frames);
        for (branch, lines) in c.branch_lines() {
            worlds
                .entry(c.snapshot.clone())
                .or_default()
                .push(leaves.len());
            leaves.push(Leaf {
                case: i,
                needles: c.memory_needles(&branch),
                branch,
                cost: cost(&lines),
                lines,
                frames: frames.clone(),
            });
        }
    }
    let total_lines: usize = leaves.iter().map(|l| l.lines.len()).sum();
    let mut nodes = Vec::new();
    let roots: Vec<(String, usize)> = worlds
        .into_iter()
        .map(|(w, ids)| (w, build(&mut nodes, &leaves, ids, 0)))
        .collect();
    let trie_lines: usize = nodes.iter().map(|n| n.lines.len()).sum();
    let tree = Tree { leaves, nodes };
    let out = PathBuf::from("target/trie-results").join(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).expect("results dir");
    let tokens = Tokens::new(jobs);
    let run = Run {
        tree: &tree,
        tokens: &tokens,
        out: &out,
    };
    let mut pids = Vec::new();
    for (world, root) in &roots {
        tokens.take(&mut pids);
        let _ = std::io::stdout().flush();
        let pid = unsafe { os::fork() };
        if pid < 0 {
            tokens.put();
            panic!("fork failed: {}", std::io::Error::last_os_error());
        }
        if pid == 0 {
            child(&tokens, || {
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
            });
        }
        pids.push(pid);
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
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

    const MAP_SHARED: i32 = 0x01;
    #[cfg(target_os = "macos")]
    const MAP_ANON: i32 = 0x1000;
    #[cfg(not(target_os = "macos"))]
    const MAP_ANON: i32 = 0x20;
    const SIGKILL: i32 = 9;

    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }

    #[repr(C)]
    struct Shared {
        active: AtomicUsize,
        peak: AtomicUsize,
        last_leaf_pid: AtomicI32,
        visited: [AtomicUsize; 32],
    }

    struct SharedMap(*mut Shared);

    impl SharedMap {
        fn new() -> Self {
            let ptr = unsafe {
                os::mmap(
                    std::ptr::null_mut(),
                    std::mem::size_of::<Shared>(),
                    PROT_RW,
                    MAP_SHARED | MAP_ANON,
                    -1,
                    0,
                )
            };
            assert!(ptr as isize != -1, "mmap shared test state");
            Self(ptr.cast())
        }
        fn get(&self) -> &Shared {
            unsafe { &*self.0 }
        }
    }

    impl Drop for SharedMap {
        fn drop(&mut self) {
            unsafe {
                os::munmap(self.0.cast(), std::mem::size_of::<Shared>());
            }
        }
    }

    fn walk_mock(
        tokens: &Tokens,
        tree: &[Vec<usize>],
        shared: &Shared,
        node: usize,
        crash_node: Option<usize>,
        panic_node: Option<usize>,
    ) {
        let cur = shared.active.fetch_add(1, Ordering::SeqCst) + 1;
        shared.peak.fetch_max(cur, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(5));
        if crash_node == Some(node) {
            shared.active.fetch_sub(1, Ordering::SeqCst);
            unsafe {
                kill(std::process::id() as i32, SIGKILL);
            }
        }
        if panic_node == Some(node) {
            shared.active.fetch_sub(1, Ordering::SeqCst);
            panic!("simulated branch panic");
        }
        match tree[node].as_slice() {
            [] => {
                shared.visited[node].fetch_add(1, Ordering::SeqCst);
                if node == tree.len() - 1 {
                    shared
                        .last_leaf_pid
                        .store(std::process::id() as i32, Ordering::SeqCst);
                }
                shared.active.fetch_sub(1, Ordering::SeqCst);
            }
            [only] => {
                shared.active.fetch_sub(1, Ordering::SeqCst);
                walk_mock(tokens, tree, shared, *only, crash_node, panic_node);
            }
            children => {
                shared.active.fetch_sub(1, Ordering::SeqCst);
                tokens.release();
                fork_branch(tokens, children, |c| {
                    walk_mock(tokens, tree, shared, c, crash_node, panic_node);
                });
            }
        }
    }

    fn run_tree(jobs: usize, crash_node: Option<usize>, panic_node: Option<usize>) {
        let tree: Vec<Vec<usize>> = vec![
            vec![1, 2, 3],
            vec![4, 5],
            vec![6, 7, 8],
            vec![9, 10],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ];
        let shared = SharedMap::new();
        let tokens = Tokens::new(jobs);
        let parent_pid = std::process::id() as i32;
        let mut pids = Vec::new();
        tokens.acquire(&mut pids);
        walk_mock(&tokens, &tree, shared.get(), 0, crash_node, panic_node);
        if HOLDING.load(Ordering::SeqCst) {
            tokens.release();
        }
        assert!(
            shared.get().peak.load(Ordering::SeqCst) <= jobs,
            "peak concurrency {} exceeded jobs {}",
            shared.get().peak.load(Ordering::SeqCst),
            jobs
        );
        if crash_node.is_none() && panic_node.is_none() {
            assert_eq!(
                shared.get().last_leaf_pid.load(Ordering::SeqCst),
                parent_pid,
                "last child chain should run in parent process"
            );
        }
        for leaf in 4..=10 {
            let expected = if crash_node == Some(leaf) || panic_node == Some(leaf) {
                0
            } else {
                1
            };
            assert_eq!(
                shared.get().visited[leaf].load(Ordering::SeqCst),
                expected,
                "leaf {leaf} visit count mismatch for jobs={jobs}"
            );
        }
        assert_eq!(
            tokens.drain_count(),
            jobs,
            "all job tokens must be returned for jobs={jobs}"
        );
    }

    #[test]
    fn token_gated_scheduling() {
        run_tree(1, None, None);
        run_tree(4, None, None);
        run_tree(1, Some(4), None);
        run_tree(4, Some(6), None);
        run_tree(1, None, Some(5));
        run_tree(4, None, Some(7));
    }
}

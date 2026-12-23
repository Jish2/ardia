import re
def edit(p, f):
    s = open(p).read(); t = f(s); assert t != s, p; open(p, 'w').write(t)
def once(s, a, b):
    assert s.count(a) == 1, (s.count(a), a); return s.replace(a, b)
open('crates/ardia-sync-merge/src/spans.rs', 'w').write('''use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Instant;

thread_local! {
    static SPENT: RefCell<BTreeMap<String, (f64, usize)>> = const { RefCell::new(BTreeMap::new()) };
}

pub struct Span(String, Instant);

pub fn span(name: impl Into<String>) -> Span {
    Span(name.into(), Instant::now())
}

impl Drop for Span {
    fn drop(&mut self) {
        let spent = self.1.elapsed().as_secs_f64() * 1000.;
        let name = std::mem::take(&mut self.0);
        SPENT.with(|all| {
            let mut all = all.borrow_mut();
            let entry = all.entry(name).or_default();
            entry.0 += spent;
            entry.1 += 1;
        });
    }
}

pub fn take() -> Vec<(String, f64, usize)> {
    let all = SPENT.with(RefCell::take);
    all.into_iter().map(|(name, (ms, n))| (name, ms, n)).collect()
}
''')
edit('crates/ardia-sync-merge/src/lib.rs', lambda s: once(s, "pub mod scope;\n", "pub mod scope;\npub mod spans;\n"))
def scope(s):
    i = s.index("fn sync_cycle("); j = s.index("\n}\n", i)
    b = s[i:j]
    b = once(b, "    for (i, adapter) in adapters.iter_mut().enumerate() {\n        if publishes_late",
             "    for (i, adapter) in adapters.iter_mut().enumerate() {\n        let _s = crate::spans::span(format!(\"4 first extract and publish {}\", adapter.prefix()));\n        if publishes_late")
    b = once(b, "    for (i, adapter) in adapters.iter_mut().enumerate() {\n        let late =",
             "    for (i, adapter) in adapters.iter_mut().enumerate() {\n        let _s = crate::spans::span(format!(\"5 second publish and apply {}\", adapter.prefix()));\n        let late =")
    n = b.count("    flush(state, transport, scope, device, now, &mut options)?;\n"); assert n == 2, n
    b = b.replace("    flush(state, transport, scope, device, now, &mut options)?;\n",
                  "    {\n        let _s = crate::spans::span(\"3 send\");\n        flush(state, transport, scope, device, now, &mut options)?;\n    }\n")
    b = once(b, "    let changed = pull(state, transport, scope, clock, now(), &options)?;\n",
             "    let changed = {\n        let _s = crate::spans::span(\"3 read\");\n        pull(state, transport, scope, clock, now(), &options)?\n    };\n")
    b = once(b, "    let compacted = compact(state, transport, scope, device, now(), &mut options, false)?;\n",
             "    let compacted = {\n        let _s = crate::spans::span(\"3 compact\");\n        compact(state, transport, scope, device, now(), &mut options, false)?\n    };\n")
    b = once(b, "    let session_prefixes: Vec<String> = adapters\n", "    let whole = crate::spans::span(\"2 sync_cycle\");\n    let session_prefixes: Vec<String> = adapters\n")
    b = b.rstrip(); k = b.rindex("    Ok(CycleResult {"); b = b[:k] + "    drop(whole);\n" + b[k:]
    return s[:i] + b + s[j:]
edit('crates/ardia-sync-merge/src/scope.rs', scope)
S = "ardia_state::sync_engine::spans::span"
def lib(s):
    i = s.index("    fn cycle_scopes("); j = s.index("\n    }\n", i); b = s[i:j]
    b = once(b, "                adapters::pinned::prepare_scope(&cx, &profile, state, now_ms());\n",
             "                {\n                    let _s = %s(\"2 prepare\");\n                    adapters::pinned::prepare_scope(&cx, &profile, state, now_ms());\n                }\n" % S)
    b = once(b, "            let cx = self.context(&inner, device, Some(&view));\n            let mut prepared = None;\n",
             "            let cx = {\n                let _s = %s(\"2 context\");\n                self.context(&inner, device, Some(&view))\n            };\n            let mut prepared = None;\n" % S)
    b = once(b, "            let mut list = adapters::profile_adapters(&cx, &profile, retire, force_passwords);\n            self.sync_one(&mut inner, &scope, vault, device, &mut list, Some(&view))?;\n",
             "            let mut list = {\n                let _s = %s(\"2 make adapters\");\n                adapters::profile_adapters(&cx, &profile, retire, force_passwords)\n            };\n            {\n                let _s = %s(\"1 sync_one of the profile\");\n                self.sync_one(&mut inner, &scope, vault, device, &mut list, Some(&view))?;\n            }\n" % (S, S))
    s = s[:i] + b + s[j:]
    a = "        let _span = ardia_profile::span(ardia_profile::Span::SyncSave);\n        for attempt in 0..2 {\n"
    return once(s, a, a.replace("        for attempt", "        let _s = %s(\"1 save\");\n        for attempt" % S))
edit('crates/ardia-sync/src/lib.rs', lib)
def tabs(s):
    i = s.index("pub fn prepare("); j = s.index("\n}\n", i); b = s[i:j]
    def wrap(b, a, name):
        assert b.count(a) == 1, (b.count(a), a)
        let, call = a.split(" = ", 1)
        ind = re.match(r" *", a).group(0)
        return b.replace(a, "%s = {\n%s    let _s = %s(\"%s\");\n%s    %s\n%s};\n" % (let, ind, S, name, ind, call.rstrip().rstrip(';'), ind))
    b = once(b, "    tab_lists::settle(cx, profile, state, mode == Mode::On, now);\n", "    {\n        let _s = %s(\"6 prepare: settle\");\n        tab_lists::settle(cx, profile, state, mode == Mode::On, now);\n    }\n" % S)
    b = wrap(b, "            let missing = joinable_orphans(cx, &s, profile, state, &closed, now);\n", "6 prepare: joinable_orphans")
    b = once(b, "            adopt_matching_tabs(cx, profile, state, &missing);\n", "            {\n                let _s = %s(\"6 prepare: adopt_matching_tabs\");\n                adopt_matching_tabs(cx, profile, state, &missing);\n            }\n" % S)
    b = wrap(b, "            let missing = orphans(&after, profile, state, &away);\n", "6 prepare: orphans again")
    b = wrap(b, "            let kept_away = tab_lists::kept_away(cx, profile, missing.clone());\n", "6 prepare: kept_away")
    return s[:i] + b + s[j:]
edit('crates/ardia-sync/src/adapters/pinned/open_tabs.rs', tabs)
def cost(s):
    return s + '''
#[test]
fn round_parts() {
    use ardia_state::sync_engine::spans;
    let shared = case("parts", KEYS, KEYS);
    shared.m.cycles(5);
    spans::take();
    const ROUNDS: usize = 30;
    let mut whole = 0.;
    for _ in 0..ROUNDS {
        whole += ms(|| shared.m.cycles(1));
    }
    let parts = spans::take();
    println!("PART whole round: {:.2} ms", whole / ROUNDS as f64);
    let mut parts: Vec<_> = parts.into_iter().collect();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (name, spent, times) in parts {
        let (each, per) = (spent / ROUNDS as f64, times as f64 / ROUNDS as f64);
        if each >= 0.05 {
            println!("PART {each:7.2} ms a round, {per:.1} times: {name}");
        }
    }
}
'''
edit('crates/ardia-sync/src/away_cost_tests.rs', cost)

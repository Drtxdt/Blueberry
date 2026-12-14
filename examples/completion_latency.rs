//! Reproducible in-process hot path. No shell, PTY, subprocesses or wall-clock sleeps.
//! Run with cargo run --locked --release --example completion_latency.
use blueberry::{completion, config::Config, engine::CommandIndex, menu, spec_catalog::Catalog};
use std::{collections::BTreeMap, hint::black_box, sync::Arc, time::Instant};

fn report(label: &str, mut samples: Vec<u128>) {
    samples.sort_unstable();
    let p = |pct: usize| samples[(samples.len() * pct).div_ceil(100) - 1] as f64 / 1000.;
    println!(
        "{label:<25} n={:<6} p50={:.2} µs  p95={:.2} µs  p99={:.2} µs",
        samples.len(),
        p(50),
        p(95),
        p(99)
    );
}

fn main() {
    if cfg!(debug_assertions) {
        eprintln!("Use --release for timing results.");
        return;
    }
    let cwd = std::env::current_dir().unwrap();
    let index = CommandIndex::default();
    let settings = Config::default();
    let environment = Arc::new(BTreeMap::new());
    let cases = [
        "git log --one",
        "git log --format=",
        "git -C . log --one",
        "cargo test --feat",
        "node --in",
        "rg --glo",
        "curl --hea",
        "sudo git log --one",
        "aws s3 ",
        "gcloud compute ",
        "code --inst",
        "git status | rg --glo",
    ];
    let init = Instant::now();
    let catalog = Catalog::builtin();
    println!(
        "native catalog init: {:.3} ms",
        init.elapsed().as_secs_f64() * 1000.
    );
    let (mut first, mut full, mut nav) = (vec![], vec![], vec![]);
    for round in 0..=1800 {
        for line in cases {
            let start = Instant::now();
            let (base, req) = completion::plan(
                &index,
                catalog,
                line,
                line.len(),
                &cwd,
                None,
                1,
                environment.clone(),
                true,
                false,
                &settings.descriptions,
            );
            let result =
                completion::merge(base, &req, [None, None], None, 100, &settings.descriptions);
            assert!(!result.candidates.is_empty(), "no matches for {line}");
            let ranked = start.elapsed();
            let draw = |selected| {
                black_box(menu::render_with_state(
                    &result.candidates,
                    selected,
                    line,
                    120,
                    &settings,
                    menu::MenuState::default(),
                    12,
                ))
            };
            black_box(draw(0));
            let rendered = start.elapsed();
            let next = Instant::now();
            black_box(draw(round % result.candidates.len()));
            let changed = next.elapsed();
            if round > 0 {
                first.push(ranked.as_nanos());
                full.push(rendered.as_nanos());
                nav.push(changed.as_nanos())
            }
        }
    }
    report("parse + rank", first);
    report("parse + rank + frame", full);
    report("redraw only", nav);
}

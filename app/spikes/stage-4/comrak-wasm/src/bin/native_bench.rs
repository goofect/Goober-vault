//! Native timings for the same parse, for the IPC side of D16 and the LiveDoc reparse
//! (D44). Usage: native_bench <large-note.md> <slices.json-lines>; prints JSON.

use std::time::Instant;

fn time<F: FnMut()>(runs: usize, mut f: F) -> f64 {
    f();
    let start = Instant::now();
    for _ in 0..runs {
        f();
    }
    start.elapsed().as_secs_f64() * 1000.0 / runs as f64
}

fn main() {
    let mut args = std::env::args().skip(1);
    let large = std::fs::read_to_string(args.next().expect("large note path")).unwrap();
    let slices = std::fs::read_to_string(args.next().expect("slices path")).unwrap();
    let full_ms = time(20, || {
        std::hint::black_box(stage4_comrak::top_level_blocks(&large));
    });
    let mut slice_ms = Vec::new();
    for line in slices.lines().filter(|l| !l.is_empty()) {
        // Each line: name<TAB>text with \n escaped as \\n.
        let (name, text) = line.split_once('\t').unwrap();
        let text = text.replace("\\n", "\n");
        let ms = time(2000, || {
            std::hint::black_box(stage4_comrak::is_single_block(&text));
        });
        slice_ms.push(format!("\"{name}\":{ms:.5}"));
    }
    println!(
        "{{\"full_parse_ms\":{full_ms:.3},\"bytes\":{},\"slice_check_ms\":{{{}}}}}",
        large.len(),
        slice_ms.join(",")
    );
}

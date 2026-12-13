use std::{hint::black_box, time::Instant};
use w7_trace_spike::{DeliveryOrder, Trace, replay_trace};

const TRACES: [(&str, &str); 2] = [
    (
        "interleaved-edits",
        include_str!("../../traces/interleaved-edits.json"),
    ),
    (
        "unicode-offsets",
        include_str!("../../traces/unicode-offsets.json"),
    ),
];

fn main() {
    let warmups = 40;
    let samples = 300;
    println!("warmups={warmups} samples={samples} replay=reverse-with-duplicates");
    println!("trace,events,initial_utf8_bytes,update_bytes,full_state_bytes,p50_us,p95_us");

    for (name, source) in TRACES {
        let trace: Trace = serde_json::from_str(source).expect("valid trace fixture");
        for _ in 0..warmups {
            black_box(
                replay_trace(&trace, DeliveryOrder::ReverseWithDuplicates).expect("warmup replay"),
            );
        }

        let mut durations = Vec::with_capacity(samples);
        let mut last = None;
        for _ in 0..samples {
            let started = Instant::now();
            let result = replay_trace(&trace, DeliveryOrder::ReverseWithDuplicates)
                .expect("measured replay");
            durations.push(started.elapsed().as_nanos());
            last = Some(black_box(result));
        }
        durations.sort_unstable();
        let p50 = durations[durations.len() / 2] as f64 / 1_000.0;
        let p95 = durations[durations.len() * 95 / 100] as f64 / 1_000.0;
        let result = last.expect("at least one sample");
        println!(
            "{name},{},{},{},{},{p50:.2},{p95:.2}",
            trace.events.len(),
            trace.initial.len(),
            result.update_payload_bytes,
            result.full_state_bytes,
        );
    }
}

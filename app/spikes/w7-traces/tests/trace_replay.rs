use w7_trace_spike::{DeliveryOrder, Trace, replay_trace};

fn fixture(source: &str) -> Trace {
    serde_json::from_str(source).expect("trace fixture should be valid JSON")
}

#[test]
fn offline_edits_converge_with_forward_and_reversed_duplicate_delivery() {
    let trace = fixture(include_str!("../traces/interleaved-edits.json"));
    let forward = replay_trace(&trace, DeliveryOrder::Forward).expect("forward replay");
    let reversed = replay_trace(&trace, DeliveryOrder::ReverseWithDuplicates)
        .expect("reversed duplicate replay");

    assert_eq!(forward.left_text, forward.right_text);
    assert_eq!(reversed.left_text, reversed.right_text);
    assert_eq!(forward.left_text, reversed.left_text);
    assert_eq!(forward.applied_events, trace.events.len());
    assert!(forward.update_payload_bytes > 0);
    assert!(forward.full_state_bytes > 0);
}

#[test]
fn unicode_trace_uses_utf16_offsets_without_splitting_characters() {
    let trace = fixture(include_str!("../traces/unicode-offsets.json"));
    let result =
        replay_trace(&trace, DeliveryOrder::ReverseWithDuplicates).expect("Unicode replay");

    assert_eq!(result.left_text, result.right_text);
    assert!(result.left_text.contains("🧭"));
    assert!(result.left_text.contains("entry"));
    assert!(result.left_text.contains("topic"));
}

use serde::Deserialize;
use yrs::updates::decoder::Decode;
use yrs::{
    ClientID, Doc, GetString, OffsetKind, Options, ReadTxn, StateVector, Text, Transact, Update,
};

#[derive(Debug, Deserialize)]
pub struct Trace {
    pub name: String,
    pub initial: String,
    pub events: Vec<EditEvent>,
}

#[derive(Debug, Deserialize)]
pub struct EditEvent {
    pub peer: u64,
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Clone, Copy)]
pub enum DeliveryOrder {
    Forward,
    ReverseWithDuplicates,
}

pub struct ReplayResult {
    pub left_text: String,
    pub right_text: String,
    pub applied_events: usize,
    pub update_payload_bytes: usize,
    pub full_state_bytes: usize,
}

struct RecordedUpdate {
    peer: u64,
    bytes: Vec<u8>,
}

pub fn replay_trace(trace: &Trace, delivery_order: DeliveryOrder) -> Result<ReplayResult, String> {
    let left = Doc::with_options(Options {
        client_id: ClientID::new(1),
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    let right = Doc::with_options(Options {
        client_id: ClientID::new(2),
        offset_kind: OffsetKind::Utf16,
        ..Options::default()
    });
    let left_text = left.get_or_insert_text("body");
    let right_text = right.get_or_insert_text("body");

    let seed = {
        let mut txn = left.transact_mut();
        left_text.insert(&mut txn, 0, &trace.initial);
        txn.encode_update_v1()
    };
    apply_update(&right, &seed)?;

    let mut recorded = Vec::with_capacity(trace.events.len());
    let mut update_payload_bytes = 0;
    for (index, event) in trace.events.iter().enumerate() {
        let (doc, text) = match event.peer {
            1 => (&left, &left_text),
            2 => (&right, &right_text),
            other => return Err(format!("event {index} uses unsupported peer {other}")),
        };
        let current = text.get_string(&doc.transact());
        let length_utf16 = current.encode_utf16().count();
        if event.from > event.to || event.to > length_utf16 {
            return Err(format!(
                "event {index} range {}..{} exceeds peer {} UTF-16 length {length_utf16}",
                event.from, event.to, event.peer
            ));
        }

        let update = {
            let mut txn = doc.transact_mut();
            if event.to > event.from {
                text.remove_range(&mut txn, event.from as u32, (event.to - event.from) as u32);
            }
            if !event.insert.is_empty() {
                text.insert(&mut txn, event.from as u32, &event.insert);
            }
            txn.encode_update_v1()
        };
        update_payload_bytes += update.len();
        recorded.push(RecordedUpdate {
            peer: event.peer,
            bytes: update,
        });
    }

    let mut indices: Vec<usize> = (0..recorded.len()).collect();
    if matches!(delivery_order, DeliveryOrder::ReverseWithDuplicates) {
        indices.reverse();
    }
    for index in indices {
        let update = &recorded[index];
        let recipient = if update.peer == 1 { &right } else { &left };
        apply_update(recipient, &update.bytes)?;
        if matches!(delivery_order, DeliveryOrder::ReverseWithDuplicates) {
            apply_update(recipient, &update.bytes)?;
        }
    }

    // Exchange state-vector diffs after delayed updates have had a chance to integrate.
    sync(&left, &right)?;
    sync(&right, &left)?;
    sync(&left, &right)?;

    let left_final = left_text.get_string(&left.transact());
    let right_final = right_text.get_string(&right.transact());
    if left_final != right_final {
        return Err("replicas did not converge to the same text".to_owned());
    }

    let full_state_bytes = state_size(&left) + state_size(&right);
    Ok(ReplayResult {
        left_text: left_final,
        right_text: right_final,
        applied_events: trace.events.len(),
        update_payload_bytes,
        full_state_bytes,
    })
}

fn apply_update(doc: &Doc, bytes: &[u8]) -> Result<(), String> {
    let update = Update::decode_v1(bytes).map_err(|error| error.to_string())?;
    doc.transact_mut()
        .apply_update(update)
        .map_err(|error| error.to_string())
}

fn sync(source: &Doc, target: &Doc) -> Result<(), String> {
    let diff = source
        .transact()
        .encode_state_as_update_v1(&target.transact().state_vector());
    apply_update(target, &diff)
}

fn state_size(doc: &Doc) -> usize {
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
        .len()
}

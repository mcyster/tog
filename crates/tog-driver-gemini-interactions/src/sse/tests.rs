use super::{ServerSentEventDecoder, SseError};

fn collect(input: &[&[u8]]) -> Vec<(Option<String>, String)> {
    let mut decoder = ServerSentEventDecoder::default();
    for chunk in input {
        decoder
            .push(chunk)
            .expect("the decoder should accept the chunk");
    }
    decoder.finish().expect("the decoder should finish");
    let mut events = Vec::new();
    while let Some(event) = decoder.next() {
        events.push((event.name, event.data));
    }
    events
}

#[test]
fn framing_handles_both_line_endings_and_event_names() {
    let events = collect(&[br#"event: step.delta
data: one

event: step.delta
data: two

"#]);

    assert_eq!(
        events,
        vec![
            (Some("step.delta".to_owned()), "one".to_owned()),
            (Some("step.delta".to_owned()), "two".to_owned()),
        ]
    );
}

#[test]
fn multi_line_data_is_joined_and_comments_are_ignored() {
    let events = collect(&[b": keep going\ndata: first\ndata: second\n\n".as_slice()]);

    assert_eq!(events, vec![(None, "first\nsecond".to_owned())]);
}

#[test]
fn utf8_characters_split_across_chunks_stay_whole() {
    let greeting = "data: héllo ☃\n\n";
    let middle = greeting.len() / 2;
    let events = collect(&[
        greeting.as_bytes()[..middle].as_ref(),
        greeting.as_bytes()[middle..].as_ref(),
    ]);

    assert_eq!(events, vec![(None, "héllo ☃".to_owned())]);
}

#[test]
fn crlf_line_endings_are_stripped() {
    let events = collect(&[b"data: hello\r\n\r\n".as_slice()]);

    assert_eq!(events, vec![(None, "hello".to_owned())]);
}

#[test]
fn a_trailing_event_without_a_blank_line_is_flushed_by_finish() {
    let events = collect(&[b"data: hello\n".as_slice()]);

    assert_eq!(events, vec![(None, "hello".to_owned())]);
}

#[test]
fn invalid_utf8_is_a_framing_error() {
    let mut decoder = ServerSentEventDecoder::default();
    let error = decoder
        .push(b"data: \xff\xfe\n\n")
        .expect_err("invalid UTF-8 should be rejected");

    assert!(matches!(error, SseError::InvalidUtf8(_)));
}

#[test]
fn clear_drops_buffered_events() {
    let mut decoder = ServerSentEventDecoder::default();
    decoder
        .push(b"data: hello\n\n".as_slice())
        .expect("the decoder should accept the chunk");
    decoder.clear();

    assert!(decoder.next().is_none());
}

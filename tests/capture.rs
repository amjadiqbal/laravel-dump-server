//! dump!, dumper!, dump_json! and the test helpers, without a server.

use laravel_dump_server::{Color, Kind, assert_no_dumps, capture, dump, dump_json, dumper, scope};

#[derive(Debug, serde::Serialize)]
struct Cart {
    items: Vec<&'static str>,
    total: u32,
}

#[tokio::test]
async fn dump_returns_its_value_and_records_where_it_was_called() {
    let (value, dumps) = capture(async {
        let n = dump!(20 + 22);
        let (a, b) = dump!("a", 'b');
        (n, a, b)
    })
    .await;
    assert_eq!(value, (42, "a", 'b'));
    assert_eq!(dumps.len(), 3);
    let first = &dumps[0];
    assert_eq!(first.kind, Kind::Dump);
    assert_eq!(first.label.as_deref(), Some("20 + 22"));
    assert_eq!(first.text, "42");
    assert_eq!(first.type_name.as_deref(), Some("i32"));
    assert!(first.file.ends_with("tests/capture.rs"), "{}", first.file);
    assert!(first.line > 0 && first.column > 0);
    assert!(
        first
            .path
            .as_deref()
            .is_some_and(|p| p.ends_with("tests/capture.rs"))
    );
}

#[tokio::test]
async fn dumper_sets_label_colour_json_messages_and_timings() {
    let cart = Cart {
        items: vec!["tea", "milk"],
        total: 7,
    };
    let (out, dumps) = capture(async {
        dumper!().label("cart").color(Color::Red).json(&cart);
        dumper!().message("checkout started");
        let c = dump_json!(cart);
        dumper!()
            .measure(
                "sleep",
                tokio::time::sleep(std::time::Duration::from_millis(5)),
            )
            .await;
        c.total
    })
    .await;
    assert_eq!(out, 7);
    assert_eq!(
        dumps.iter().map(|d| d.kind).collect::<Vec<_>>(),
        [Kind::Json, Kind::Message, Kind::Json, Kind::Measure]
    );
    assert_eq!(dumps[0].color, Some(Color::Red));
    assert_eq!(dumps[0].value.as_ref().unwrap()["items"][1], "milk");
    assert_eq!(dumps[1].text, "checkout started");
    assert_eq!(dumps[3].label.as_deref(), Some("sleep"));
    assert!(dumps[3].text.ends_with(" ms"));
}

#[tokio::test]
async fn pretty_debug_output_is_multiline() {
    let (_, dumps) = capture(async {
        dump!(Cart {
            items: vec!["x"],
            total: 1
        });
    })
    .await;
    assert!(dumps[0].text.contains("items: [\n"), "{}", dumps[0].text);
    assert!(dumps[0].type_name.as_deref().unwrap().ends_with("Cart"));
}

#[tokio::test]
async fn scope_groups_dumps_of_a_job() {
    let (_, dumps) = capture(scope("job", "SendInvoice", async {
        dump!(1);
        dump!(2);
    }))
    .await;
    let a = dumps[0].context.clone().unwrap();
    let b = dumps[1].context.clone().unwrap();
    assert_eq!(a.title(), "job SendInvoice");
    assert_eq!(a.id, b.id);
}

#[tokio::test]
async fn assert_no_dumps_passes_clean_code() {
    assert_eq!(assert_no_dumps(async { 5 }).await, 5);
}

#[tokio::test]
#[should_panic(expected = "expected no dumps, found 1")]
async fn assert_no_dumps_catches_a_stray_dump() {
    assert_no_dumps(async {
        dump!("left over");
    })
    .await;
}

#[test]
#[should_panic(expected = "dd() at")]
fn dd_dumps_then_stops() {
    laravel_dump_server::configure(laravel_dump_server::Settings {
        enabled: false,
        addr: "127.0.0.1:1".into(),
        fallback: laravel_dump_server::Fallback::None,
    });
    let order = 3;
    laravel_dump_server::dd!(order);
}

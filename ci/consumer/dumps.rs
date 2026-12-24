// Routes added to a fresh laravel/rust app by ci/consumer/setup.sh.
use laravel::prelude::*;
use laravel_dump_server::{Color, dump, dumper};
use serde_json::json;

pub fn routes(route: &mut Router) {
    route.get("/dumps/order", order);
}

async fn order() -> Json<serde_json::Value> {
    let total = dump!(19 + 23);
    dumper!().label("order").color(Color::Blue).json(&json!({ "total": total }));
    Json(json!({ "total": total }))
}

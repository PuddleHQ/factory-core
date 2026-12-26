//! The connection that breaks at a chosen request.

use fc_testkit::{Cut, Lost, test_db};
use tokio_postgres::NoTls;

#[tokio::test]
#[should_panic(expected = "a test server listens on a socket")]
async fn a_server_on_another_machine_is_none_to_cut_off() {
    drop(Cut::new(
        "postgresql://u@db.example/factory",
        0,
        Lost::Request,
    ));
}

/// Both requests are on their way before Postgres answers the first.
#[tokio::test]
async fn only_the_answer_to_the_chosen_request_gets_lost_and_postgres_has_carried_it_out() {
    let db = test_db().await;
    let cut = Cut::new(&db.url, 1, Lost::Answer);
    let (client, connection) = tokio_postgres::connect(&cut.url, NoTls).await.unwrap();
    tokio::spawn(connection);

    let (first, second) = tokio::join!(
        client.batch_execute("select pg_sleep(0.2)"),
        client.batch_execute("create table made ()"),
    );

    first.unwrap();
    assert!(second.unwrap_err().is_closed());
    assert!(cut.happened());
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    client.batch_execute("table made").await.unwrap();
}

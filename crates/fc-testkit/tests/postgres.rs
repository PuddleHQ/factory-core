//! The embedded Postgres server that `test_db` starts.

use fc_testkit::test_db;
use tokio_postgres::NoTls;

/// A TCP port has to be chosen before the server binds it, and another
/// process can take it in between; the server then does not start. A server
/// that listens on no TCP address cannot lose that race.
#[tokio::test]
async fn the_test_server_takes_no_tcp_port() {
    let db = test_db().await;
    let (client, connection) = tokio_postgres::connect(&db.url, NoTls).await.unwrap();
    tokio::spawn(connection);
    let row = client
        .query_one(
            "select current_setting('listen_addresses'), inet_server_port()",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "", "the addresses it listens on");
    assert_eq!(
        row.get::<_, Option<i32>>(1),
        None,
        "the TCP port this connection arrived on"
    );
}

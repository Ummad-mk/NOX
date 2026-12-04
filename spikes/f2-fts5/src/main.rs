fn main() {
    let conn = rusqlite::Connection::open_in_memory().expect("open");
    conn.execute_batch("CREATE VIRTUAL TABLE t USING fts5(a);")
        .expect("create fts5");
    conn.execute("INSERT INTO t(a) VALUES (?1)", ["hello world"])
        .expect("insert");
    let hits: i64 = conn
        .query_row("SELECT count(*) FROM t WHERE t MATCH ?1", ["hello"], |r| r.get(0))
        .expect("match");
    println!("fts5 match count = {hits}");
    assert_eq!(hits, 1);
    println!("F2 OK: rusqlite bundled + FTS5 works");
}

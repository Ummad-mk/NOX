fn main() {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(a);").unwrap();
    c.execute("INSERT INTO t(a) VALUES ('hello world')", []).unwrap();
    let n: i64 = c.query_row("SELECT count(*) FROM t WHERE t MATCH 'hello'", [], |r| r.get(0)).unwrap();
    println!("fts5 match count = {n}");
}


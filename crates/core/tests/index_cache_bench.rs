//! D42 cache benchmark. Run explicitly because the largest fixture has millions of rows:
//! `cargo test --release -p notes-core --test index_cache_bench -- --ignored --nocapture`.

use std::time::Instant;

use rusqlite::{Connection, params};
use tempfile::tempdir;

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn plan(conn: &Connection, sql: &str, id: i64) -> rusqlite::Result<Vec<String>> {
    conn.prepare(sql)?
        .query_map([id], |row| row.get(3))?
        .collect()
}

fn scalar(conn: &Connection, sql: &str, id: i64) -> rusqlite::Result<i64> {
    conn.query_row(sql, [id], |row| row.get(0))
}

fn sample_query_ms(conn: &Connection, sql: &str, id: i64, repetitions: usize) -> f64 {
    let start = Instant::now();
    for _ in 0..repetitions {
        let mut stmt = conn.prepare_cached(sql).unwrap();
        let rows = stmt
            .query_map([id], |row| row.get::<_, rusqlite::types::Value>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        std::hint::black_box(rows);
    }
    elapsed_ms(start) / repetitions as f64
}

fn run_fixture(size: i64) -> rusqlite::Result<()> {
    let directory = tempdir().unwrap();
    let conn = Connection::open(directory.path().join("cache-benchmark.sqlite"))?;
    conn.pragma_update(None, "journal_mode", "OFF")?;
    conn.pragma_update(None, "synchronous", "OFF")?;
    conn.pragma_update(None, "temp_store", "FILE")?;
    conn.pragma_update(None, "cache_size", -131_072_i64)?;
    conn.execute_batch(
        "CREATE TABLE blocks(block_id INTEGER PRIMARY KEY, parent_id INTEGER);
         CREATE INDEX blocks_parent ON blocks(parent_id);
         CREATE TABLE properties(
           property_id INTEGER PRIMARY KEY,
           block_id INTEGER NOT NULL,
           key TEXT NOT NULL,
           value_num REAL NOT NULL
         );
         CREATE INDEX properties_block_key ON properties(block_id,key);
         CREATE VIEW block_ancestry AS
         WITH RECURSIVE walk(block_id,ancestor_id,depth) AS (
           SELECT block_id,block_id,0 FROM blocks
           UNION ALL
           SELECT w.block_id,b.parent_id,w.depth+1
             FROM walk w JOIN blocks b ON b.block_id=w.ancestor_id
            WHERE b.parent_id IS NOT NULL AND w.depth<256
         ) SELECT block_id,ancestor_id,depth FROM walk;
         CREATE VIEW property_candidates AS
         SELECT a.block_id AS target_id,p.key,p.property_id,a.depth
           FROM block_ancestry a JOIN properties p ON p.block_id=a.ancestor_id;
         CREATE VIEW effective_properties AS
         WITH ranked AS (
           SELECT c.target_id,c.key,c.property_id,c.depth,
                  ROW_NUMBER() OVER (
                    PARTITION BY c.target_id,c.key ORDER BY c.depth,p.property_id
                  ) AS rn
             FROM property_candidates c JOIN properties p ON p.property_id=c.property_id
         )
         SELECT r.target_id,r.key,p.value_num,p.block_id AS source_block_id,r.depth
           FROM ranked r JOIN properties p ON p.property_id=r.property_id WHERE r.rn=1;",
    )?;

    let populate_start = Instant::now();
    conn.execute(
        "WITH RECURSIVE seq(id) AS (
           VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id < ?1
         )
         INSERT INTO blocks(block_id,parent_id)
         SELECT id,CASE WHEN id % 5 = 1 THEN NULL ELSE id-1 END FROM seq",
        [size],
    )?;
    conn.execute(
        "INSERT INTO properties(block_id,key,value_num)
         SELECT block_id,'metric',block_id % 997 FROM blocks",
        [],
    )?;
    let populate_ms = elapsed_ms(populate_start);

    let probe = size - 1;
    let ancestry_view_query =
        "SELECT ancestor_id FROM block_ancestry WHERE block_id=?1 ORDER BY depth";
    let ancestry_plan = plan(
        &conn,
        &format!("EXPLAIN QUERY PLAN {ancestry_view_query}"),
        probe,
    )?;
    let ancestry_build_start = Instant::now();
    conn.execute(
        "CREATE TABLE cache_block_ancestry AS SELECT * FROM block_ancestry",
        [],
    )?;
    conn.execute(
        "CREATE INDEX ancestry_cache_target ON cache_block_ancestry(block_id,depth)",
        [],
    )?;
    let ancestry_build_ms = elapsed_ms(ancestry_build_start);
    let ancestry_cache_query =
        "SELECT ancestor_id FROM cache_block_ancestry WHERE block_id=?1 ORDER BY depth";
    let view_ancestry_ms = sample_query_ms(&conn, ancestry_view_query, probe, 3);
    let cache_ancestry_ms = sample_query_ms(&conn, ancestry_cache_query, probe, 100);
    let ancestry_view_count = scalar(
        &conn,
        "SELECT count(*) FROM block_ancestry WHERE block_id=?1",
        probe,
    )?;
    let ancestry_cache_count = scalar(
        &conn,
        "SELECT count(*) FROM cache_block_ancestry WHERE block_id=?1",
        probe,
    )?;
    assert_eq!(ancestry_view_count, ancestry_cache_count);

    let property_view_query =
        "SELECT value_num FROM effective_properties WHERE target_id=?1 AND key='metric'";
    let property_plan = plan(
        &conn,
        &format!("EXPLAIN QUERY PLAN {property_view_query}"),
        probe,
    )?;
    let property_build_start = Instant::now();
    conn.execute(
        "CREATE TABLE cache_effective_properties AS SELECT * FROM effective_properties",
        [],
    )?;
    conn.execute(
        "CREATE UNIQUE INDEX effective_cache_target_key ON cache_effective_properties(target_id,key)",
        [],
    )?;
    let property_build_ms = elapsed_ms(property_build_start);
    let property_cache_query =
        "SELECT value_num FROM cache_effective_properties WHERE target_id=?1 AND key='metric'";
    let view_property_ms = sample_query_ms(&conn, property_view_query, probe, 3);
    let cache_property_ms = sample_query_ms(&conn, property_cache_query, probe, 100);
    let view_value: f64 = conn.query_row(property_view_query, [probe], |row| row.get(0))?;
    let cached_value: f64 = conn.query_row(property_cache_query, [probe], |row| row.get(0))?;
    assert_eq!(view_value, cached_value);

    let next = size + 1;
    let incremental_ancestry_start = Instant::now();
    conn.execute(
        "INSERT INTO blocks(block_id,parent_id) VALUES(?1,?2)",
        params![next, probe],
    )?;
    conn.execute(
        "INSERT INTO cache_block_ancestry(block_id,ancestor_id,depth)
         SELECT ?1,?1,0 UNION ALL
         SELECT ?1,ancestor_id,depth+1 FROM cache_block_ancestry WHERE block_id=?2",
        params![next, probe],
    )?;
    let incremental_ancestry_ms = elapsed_ms(incremental_ancestry_start);

    let incremental_property_start = Instant::now();
    conn.execute(
        "INSERT INTO properties(block_id,key,value_num) VALUES(?1,'metric',?1 % 997)",
        [next],
    )?;
    conn.execute(
        "INSERT INTO cache_effective_properties(target_id,key,value_num,source_block_id,depth)
         SELECT ?1,key,value_num,source_block_id,depth+1
           FROM cache_effective_properties WHERE target_id=?2",
        params![next, probe],
    )?;
    conn.execute(
        "INSERT INTO cache_effective_properties(target_id,key,value_num,source_block_id,depth)
         VALUES(?1,'metric',?1 % 997,?1,0)
         ON CONFLICT(target_id,key) DO UPDATE SET
           value_num=excluded.value_num,source_block_id=excluded.source_block_id,depth=0",
        [next],
    )?;
    let incremental_property_ms = elapsed_ms(incremental_property_start);
    let ancestry_matches = scalar(
        &conn,
        "SELECT count(*) FROM (
           SELECT ancestor_id,depth FROM block_ancestry WHERE block_id=?1
           EXCEPT SELECT ancestor_id,depth FROM cache_block_ancestry WHERE block_id=?1
         )",
        next,
    )?;
    let property_matches = scalar(
        &conn,
        "SELECT count(*) FROM (
           SELECT target_id,key,value_num,source_block_id,depth
             FROM effective_properties WHERE target_id=?1
           EXCEPT
           SELECT target_id,key,value_num,source_block_id,depth
             FROM cache_effective_properties WHERE target_id=?1
         )",
        next,
    )?;
    assert_eq!(ancestry_matches, 0);
    assert_eq!(property_matches, 0);

    eprintln!(
        "D42 fixture rows={size}: populate={populate_ms:.1}ms; ancestry view/cache query={view_ancestry_ms:.3}/{cache_ancestry_ms:.3}ms, cache build={ancestry_build_ms:.1}ms, incremental={incremental_ancestry_ms:.3}ms, rows={ancestry_view_count}; effective view/cache query={view_property_ms:.3}/{cache_property_ms:.3}ms, cache build={property_build_ms:.1}ms, incremental={incremental_property_ms:.3}ms"
    );
    eprintln!("  ancestry filtered plan: {}", ancestry_plan.join(" | "));
    eprintln!("  properties filtered plan: {}", property_plan.join(" | "));
    Ok(())
}

#[test]
#[ignore = "multi-million row D42 benchmark; run explicitly in release mode"]
fn d42_reference_view_and_candidate_cache_benchmark() {
    let version: String = Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .unwrap();
    eprintln!("D42 SQLite version {version}");
    let sizes = std::env::var("NOTES_CACHE_BENCHMARK_SIZES")
        .unwrap_or_else(|_| "50000,500000,1500000".to_string());
    for size in sizes.split(',').map(|size| size.parse::<i64>().unwrap()) {
        run_fixture(size).unwrap();
    }
}

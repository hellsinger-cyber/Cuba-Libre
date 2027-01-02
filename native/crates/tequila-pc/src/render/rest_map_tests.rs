// Compiled in rest::tests. The units are actual pool scans, not displayed
// frames. These tests exercise the production selector, without a live game.
#[test]
fn v27_map_last_menu_pass_survives_until_an_ordered_writer_and_rechecks_both_stamps() {
    let b = Books::default();
    let [ui, world, new, separate] = [1, 1, 1, 2].map(|p| Turns::of(vec![p]));
    let all = [(1, &ui, 64*MIB), (2, &world, MIB), (3, &new, MIB), (4, &separate, 32*MIB)];
    let open = Visit { open: 10, ..Default::default() };
    let closed = Visit { close: 20, ..open };
    b.now.store(19, Relaxed);
    ui.written(19);
    separate.written(19);
    assert!(b.select_pool(all.iter().copied(), Enough, true, open, false, true).is_empty());
    // The final menu pass crosses the input switch. The new world target
    // has no record of an earlier write inside this visit.
    for t in [&ui, &new, &separate] { t.written(23); }
    b.now.store(26, Relaxed);
    world.written(24);
    assert!(b.select_pool(all.iter().copied(), Little, true, closed, false, true).is_empty());
    assert_eq!(lock(&b.looked).found.handoff_blocked, 96*MIB);
    world.written(27);
    assert!(b.select_pool(all.iter().copied(), Little, true, closed, false, false).is_empty());
    assert!(b.select_pool(all.iter().copied(), Enough, true, closed, false, true).is_empty());
    let picks = b.select_pool(all.iter().copied(), Short, true, closed, false, true);
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].index, 0);
    assert!(picks[0].handoff);
    assert!(picks[0].early() && picks[0].valid(&b, &ui, Short, true));
    ui.used(b.now());
    assert!(!picks[0].valid(&b, &ui, Short, true));
    ui.used.store(23, Relaxed);
    ui.written.store(24, Relaxed);
    assert!(!picks[0].valid(&b, &ui, Short, true));
}

#[test]
fn v27_map_handoff_excludes_older_visits_and_bounds_recreation() {
    let visit = Visit { open: 14, close: 20, since: None };
    assert!(!visit.handoff(23, 20, 20, 13));
    assert!(!visit.handoff(23, 20, 20, 14));
    assert!(!visit.handoff(23, 20, 20, 20));
    assert!(!visit.handoff(22, 20, 19, 19));
    assert!(visit.handoff(23, 20, 19, 19));
    assert!(visit.handoff(31, 28, 28, 19));
    assert!(!visit.handoff(32, 29, 29, 19));
    assert!(!visit.handoff(37, 28, 28, 19));
    let b = Books::default();
    let [a, c, world] = [1, 1, 1].map(|p| Turns::of(vec![p]));
    let all = [(1, &a, 95*MIB), (2, &c, 95*MIB), (3, &world, MIB)];
    for &(id, t, bytes) in &all[..2] {
        b.went(id, bytes);
        b.made(id, bytes);
        t.menu_write.store(19, Relaxed);
        t.written(20);
    }
    world.written(23);
    b.now.store(23, Relaxed);
    assert!(b.select_pool(all.iter().copied(), Short, true, visit, false, true).is_empty());
    let picks = b.select_pool(all.iter().copied(), Little, true, visit, false, true);
    assert_eq!(picks.len(), 1);
    assert!(picks[0].early());
}

#[test]
fn v211_short_visit_and_reopen_stay_bounded() {
    let at = Instant::now();
    let mut visit = Visit::default();
    assert!(!visit.protect(1, at, MAP_RESERVE, Short));
    visit.step(10, true, at);
    visit.step(40, true, at + Duration::from_secs(12));
    assert!(visit.protect(40, at + Duration::from_secs(12), MAP_RESERVE, Short));
    assert!(!visit.protect(40, at, MAP_RESERVE - 1, Short));
    assert!(!visit.protect(40, at, MAP_RESERVE, Little));
    assert!(!visit.protect(40, at, MAP_RESERVE, Enough));
    assert!(!visit.protect(40, at + MAP_HOLD, MAP_RESERVE, Short));
    assert!(visit.recent(2) && visit.recent(10));
    assert!(!visit.recent(0) && !visit.recent(1) && !visit.recent(11));
    visit.step(41, false, at);
    assert!(visit.protect(41, at, MAP_RESERVE, Short));
    assert!(!visit.protect(42, at, MAP_RESERVE, Short));
    visit.step(43, true, at);
    assert_eq!((visit.open, visit.close), (43, 0));
    assert!(!visit.reclaim(44, 37, 37));
    visit.step(48, false, at);
    visit.step(49 + MAP_RECOVERY, false, at);
    assert_eq!(visit.open, 0);
}

#[test]
fn v211_replays_thirty_fps_menu_with_and_without_reserve() {
    // At 30 fps these 35 inspections stand for 14 seconds. Keep three
    // recently used targets only if the existing DXGI budget permits.
    for (free, left, expected) in [(400, Short, 0), (300, Short, 315), (150, Little, 315)] {
        let books = Books::default();
        let [a, b, c, ui] = [1, 2, 3, 4].map(|p| Turns::of(vec![p, 5]));
        let all = [(1, &a, 119*MIB), (2, &b, 128*MIB), (3, &c, 68*MIB), (4, &ui, MIB)];
        for x in [&a, &b, &c] { x.written(books.now()); }
        let mut alive = all.to_vec();
        let mut visit = Visit::default();
        let at = Instant::now();
        let mut retired = 0;
        for i in 0..35 {
            let time = at + Duration::from_millis(i * 400);
            let now = books.now();
            visit.step(now, true, time);
            ui.written(now);
            let hold = visit.protect(now, time, free*MIB, left);
            let picks = books.select(alive.iter().copied(), left, true, visit, hold);
            let mut ids = Vec::new();
            for p in picks {
                let (id, t, bytes) = alive[p.index];
                assert!(p.valid(&books, t, left, true));
                books.went(id, bytes);
                retired += bytes;
                ids.push(id);
            }
            alive.retain(|(id, _, _)| !ids.contains(id));
        }
        assert_eq!(retired, expected*MIB);
        visit.step(books.now(), false, at + Duration::from_secs(14));
        for x in [&a, &b, &c] { x.written(books.now()); }
        assert!(books.select(alive.iter().copied(), left, true, visit, false).is_empty());
    }
}

#[test]
fn v211_deferral_does_not_hold_unrelated_targets_or_exceed_cap() {
    let books = Books::default();
    let pool: Vec<_> = (0..8).map(|_| Turns::of(vec![1])).collect();
    for x in &pool[..6] { x.written(15); }
    pool[6].written(1);
    pool[7].written(30);
    books.now.store(30, Relaxed);
    let visit = Visit { open: 16, ..Default::default() };
    let picked = books.select(pool.iter().enumerate().map(|(i, t)| (i, t, 64*MIB)), Short, true, visit, true);
    assert_eq!(lock(&books.looked).found.deferred, MAP_LIMIT);
    assert_eq!(picked.iter().map(|p| p.index).collect::<Vec<_>>(), [5, 6]);
}

#[test]
fn v211_recovery_requires_overwrite_and_rechecks_after_racing_use() {
    let books = Books::default();
    let [ui, private, world, mixed, previous, read_only] = [1, 2, 1, 1, 1, 1].map(|p| Turns::of(vec![p]));
    ui.written(19);
    private.written(19); // no alias
    mixed.written(20); // close scan includes world draws
    previous.written(14); // opening scan is ambiguous too
    read_only.used(19);
    world.written(20); // not later than the transition
    let all = [(1, &ui, 95*MIB), (2, &private, MIB), (3, &world, MIB), (4, &mixed, MIB), (5, &previous, MIB), (6, &read_only, MIB)];
    let visit = Visit { open: 14, close: 20, since: None };
    books.now.store(22, Relaxed);
    assert!(books.select(all.iter().copied(), Short, true, visit, false).is_empty());
    world.written(books.now());
    assert!(books.select(all.iter().copied(), Enough, true, visit, false).is_empty());
    let picks = books.select(all.iter().copied(), Short, true, visit, false);
    assert_eq!(picks.len(), 1);
    let p = &picks[0];
    assert!(p.early() && p.index == 0 && p.valid(&books, &ui, Short, true));
    assert!(!p.handoff);
    ui.used(books.now());
    assert!(!p.valid(&books, &ui, Short, true));
}

#[test]
fn v211_returned_targets_keep_backoff_unless_tight_and_batches_stay_limited() {
    let books = Books::default();
    let [a, b, world] = [1, 1, 1].map(|p| Turns::of(vec![p]));
    let all = [(1, &a, 95*MIB), (2, &b, 95*MIB), (3, &world, MIB)];
    for (id, t, bytes) in &all[..2] {
        books.went(*id, *bytes);
        books.made(*id, *bytes);
        t.written(18);
    }
    world.written(22);
    books.now.store(22, Relaxed);
    let visit = Visit { open: 10, close: 20, since: None };
    assert!(books.select(all.iter().copied(), Short, true, visit, false).is_empty());
    assert!(books.select(all.iter().copied(), Little, true, Visit::default(), false).is_empty());
    let picks = books.select(all.iter().copied(), Little, true, visit, false);
    assert_eq!(picks.len(), 1);
    assert!(picks[0].early());
    assert!(!visit.reclaim(21, 19, 19));
    assert!(!visit.reclaim(21 + MAP_RECOVERY, 18, 18));
}

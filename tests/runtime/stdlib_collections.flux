struct Bag {
    map: HashMap<i64, i64>,
    bytes: Bytes
}

fn build_map() -> HashMap<i64, i64> {
    let mut m = hash_map_new::<i64, i64>();
    m.insert(7, 70);
    m.insert(9, 90);
    return m;
}

fn map_len_owned(m: HashMap<i64, i64>) -> usize {
    return m.len();
}

fn fill_ref(m: &mut HashMap<i64, i64>, base: i64, n: i64) {
    let mut i: i64 = 0;
    while i < n {
        m.insert(base + i, i * 2);
        i += 1;
    }
}

fn main() -> i32 {
    // HashMap: collisions, overwrite, backward-shift deletion, reinsertion.
    let mut m = hash_map_with_capacity::<i64, i64>(4);
    let mut model: [i64; 251] = [-1; 251];
    let mut i: usize = 0;
    while i < 1000 {
        let k: usize = (i * 37) % 251;
        let val: i64 = (i as i64) * 3 - 5;
        let is_new = m.insert(k as i64, val);
        if is_new != (model[k] == -1) {
            println("insert-flag-mismatch");
        }
        model[k] = val;
        i += 1;
    }
    println(m.len());
    let mut lookup_ok = true;
    let mut k: i64 = 0;
    while k < 251 {
        if m.get_or(k, -999) != model[k as usize] {
            lookup_ok = false;
        }
        k += 1;
    }
    println(lookup_ok);
    // Remove all keys divisible by 3; this forces many backward shifts.
    let mut removed: i64 = 0;
    k = 0;
    while k < 251 {
        if k % 3 == 0 {
            if m.remove_or(k, -999) != model[k as usize] {
                println("remove-value-mismatch");
            }
            model[k as usize] = -1;
            removed += 1;
        }
        k += 1;
    }
    println(removed);
    println(m.len());
    let mut after_remove_ok = true;
    k = 0;
    while k < 251 {
        let want: i64 = if model[k as usize] == -1 { -999 } else { model[k as usize] };
        if m.get_or(k, -999) != want {
            after_remove_ok = false;
        }
        if m.remove_or(k, -999) != want {
            after_remove_ok = false;
        }
        model[k as usize] = -1;
        k += 1;
    }
    println(after_remove_ok);
    println(m.len());
    println(m.is_empty());
    // Refill to exercise growth again after deletion and shrinking.
    k = 0;
    while k < 400 {
        let key = k % 137;
        m.insert(key, key * 11);
        model[key as usize] = key * 11;
        k += 1;
    }
    println(m.len());
    let mut kn = m.keys_to_vec();
    let mut vn = m.values_to_vec();
    sort(&mut kn);
    sort(&mut vn);
    let mut ksum: i64 = 0;
    let mut vsum: i64 = 0;
    let mut si: usize = 0;
    while si < kn.len() {
        ksum += kn[si];
        vsum += vn[si];
        si += 1;
    }
    println(ksum);
    println(vsum);
    println(kn.len());
    println(vn.len());
    m.clear();
    println(m.len());
    println(m.is_empty());
    m.reserve(64);
    fill_ref(&mut m, 1000, 20);
    println(m.get_or(1019, 0));
    println(m.get_or(999, -1));

    // Owned moves, functions returning collections, struct fields.
    let returned = build_map();
    println(returned.len());
    println(map_len_owned(returned));
    let mut moved = hash_map_new::<i64, i64>();
    fill_ref(&mut moved, 5, 4);
    let bag = Bag { map: moved, bytes: bytes_from_str("bag") };
    println(bag.map.get_or(7, 0));
    println(bag.map.len());
    println(bag.bytes.len());
    println(bag.bytes.get(0));
    {
        let mut scoped = hash_set_new::<i64>();
        scoped.insert(1);
        scoped.insert(2);
        println(scoped.len());
    }
    println("scope-dropped");

    // String keys and string values.
    let mut sm = hash_map_new::<str, i64>();
    sm.insert("alpha", 1);
    sm.insert("beta", 2);
    sm.insert("alpha", 3);
    sm.insert("delta", 4);
    println(sm.len());
    println(sm.get_or("alpha", 0));
    println(sm.get_or("gamma", -1));
    println(sm.contains("beta"));
    println(sm.remove_or("beta", 0));
    println(sm.remove_or("beta", 0));
    println(sm.len());
    let mut vs = hash_map_new::<i64, str>();
    vs.insert(1, "one");
    vs.insert(2, "two");
    vs.insert(1, "uno");
    println(vs.len());
    println(vs.get_or(1, "none"));
    println(vs.get_or(2, "none"));
    println(vs.get_or(3, "none"));
    println(vs.remove_or(2, "none"));
    println(vs.remove_or(2, "none"));
    println(vs.len());

    // Bool-key map and set.
    let mut bm = hash_map_new::<bool, i64>();
    bm.insert(true, 10);
    bm.insert(false, 20);
    bm.insert(true, 30);
    println(bm.len());
    println(bm.get_or(true, 0));
    println(bm.get_or(false, 0));
    println(bm.contains(true));
    println(bm.remove_or(false, -1));
    println(bm.contains(false));
    let mut bs = hash_set_new::<bool>();
    bs.insert(true);
    bs.insert(false);
    bs.insert(true);
    println(bs.len());
    println(bs.contains(true));
    println(bs.contains(false));
    println(bs.remove(false));
    println(bs.remove(false));
    println(bs.len());

    // HashSet i64 stress with collisions and removals.
    let mut hs = hash_set_with_capacity::<i64>(4);
    i = 0;
    while i < 600 {
        hs.insert(((i * 53) % 181) as i64);
        i += 1;
    }
    println(hs.len());
    let mut hsvec = hs.to_vec();
    sort(&mut hsvec);
    let mut hsum: i64 = 0;
    let mut hi: usize = 0;
    while hi < hsvec.len() {
        hsum += hsvec[hi];
        hi += 1;
    }
    println(hsum);
    k = 0;
    while k < 181 {
        if k % 2 == 0 {
            if !hs.remove(k) {
                println("set-remove-miss");
            }
        }
        k += 1;
    }
    println(hs.len());
    let mut survive = true;
    k = 0;
    while k < 181 {
        let want = k % 2 == 1;
        if hs.contains(k) != want {
            survive = false;
        }
        k += 1;
    }
    println(survive);
    hs.clear();
    println(hs.is_empty());
    hs.insert(77);
    println(hs.contains(77));

    // Deque ring wraparound and growth.
    let mut dq = deque_with_capacity::<i64>(3);
    for x in 0..50 {
        dq.push_back(x);
    }
    let mut front_sum: i64 = 0;
    for x in 0..20 {
        front_sum += dq.pop_front_or(-1);
    }
    for x in 0..20 {
        dq.push_front(100 + x);
    }
    println(dq.len());
    println(dq.front_or(-1));
    println(dq.back_or(-1));
    println(dq.get(19));
    println(dq.get(20));
    println(front_sum);
    let dv = dq.to_vec();
    println(dv.len());
    println(dv[0]);
    println(dv[19]);
    println(dv[20]);
    println(dv[dv.len() - 1]);
    let mut back_sum: i64 = 0;
    for x in 0..25 {
        back_sum += dq.pop_back_or(-1);
    }
    println(back_sum);
    println(dq.len());
    dq.clear();
    println(dq.is_empty());
    println(dq.pop_front_or(42));
    println(dq.pop_back_or(43));
    println(dq.front_or(44));
    println(dq.back_or(45));
    dq.push_back(9);
    println(dq.front_or(0));
    println(dq.back_or(0));

    // Queue FIFO.
    let mut q = queue_with_capacity::<i64>(2);
    for x in 0..37 {
        q.enqueue(x);
    }
    let mut qsum: i64 = 0;
    for x in 0..20 {
        qsum += q.dequeue_or(-1);
    }
    for x in 0..10 {
        q.enqueue(100 + x);
    }
    println(q.len());
    println(q.front_or(-1));
    println(qsum);
    let qv = q.to_vec();
    println(qv.len());
    println(qv[0]);
    println(qv[qv.len() - 1]);
    let mut qrest: i64 = 0;
    while !q.is_empty() {
        qrest += q.dequeue_or(-1);
    }
    println(qrest);
    println(q.dequeue_or(777));

    // Priority queue min-heap, all numeric kinds.
    let mut pq = priority_queue_new::<i64>();
    let vals: [i64; 8] = [5, -3, 9, 0, 5, 100, -50, 7];
    for x in 0..8 {
        pq.push(vals[x]);
    }
    println(pq.len());
    println(pq.peek_or(999));
    let mut out_sum: i64 = 0;
    let mut ordered = true;
    let mut prev: i64 = -1000000;
    while !pq.is_empty() {
        let v = pq.pop_or(999);
        if v < prev {
            ordered = false;
        }
        prev = v;
        out_sum += v;
    }
    println(ordered);
    println(out_sum);
    println(pq.pop_or(123));
    println(pq.peek_or(124));
    let mut pqf = priority_queue_new::<f64>();
    pqf.push(3.5);
    pqf.push(-1.25);
    pqf.push(0.0);
    pqf.push(-1.25);
    println(pqf.pop_or(0.0));
    println(pqf.pop_or(0.0));
    println(pqf.pop_or(0.0));
    println(pqf.pop_or(9.0));
    let mut pqu = priority_queue_new::<u64>();
    pqu.push(18446744073709551615);
    pqu.push(1);
    pqu.push(9223372036854775808);
    println(pqu.pop_or(0));
    println(pqu.pop_or(0));
    println(pqu.pop_or(0));

    // LinkedList arena recycling and str elements.
    let mut ll = linked_list_new::<i64>();
    for x in 0..150 {
        if x % 2 == 0 {
            ll.push_back(x);
        } else {
            ll.push_front(x);
        }
    }
    println(ll.len());
    println(ll.front_or(-1));
    println(ll.back_or(-1));
    let mut lsum: i64 = 0;
    for x in 0..40 {
        lsum += ll.pop_front_or(-1);
        lsum += ll.pop_back_or(-1);
    }
    println(lsum);
    println(ll.len());
    println(ll.front_or(-1));
    println(ll.back_or(-1));
    // Pop everything, then reuse recycled nodes.
    while !ll.is_empty() {
        ll.pop_front_or(-1);
    }
    println(ll.pop_front_or(5));
    println(ll.pop_back_or(6));
    for x in 0..80 {
        ll.push_back(x);
    }
    println(ll.front_or(-1));
    println(ll.back_or(-1));
    println(ll.len());
    ll.clear();
    println(ll.is_empty());
    let mut lls = linked_list_new::<str>();
    lls.push_back("b");
    lls.push_front("a");
    lls.push_back("c");
    println(lls.pop_front_or("?"));
    println(lls.pop_back_or("?"));
    println(lls.pop_front_or("?"));
    println(lls.pop_back_or("!"));
    println(lls.to_vec().len());

    // Bytes grow, truncate, shrink, compare with str.
    let mut b = bytes_with_capacity(2);
    for x in 0..300 {
        b.push_byte((x * 7) % 256);
    }
    println(b.len());
    println(b.get(0));
    println(b.get(1));
    println(b.get(255));
    println(b.get(299));
    b.truncate(257);
    b.reserve(10);
    b.shrink_to_fit();
    println(b.len());
    println(b.get(256));
    let s = b.to_string();
    println(s.len());
    b.clear();
    println(b.is_empty());
    return 0;
}

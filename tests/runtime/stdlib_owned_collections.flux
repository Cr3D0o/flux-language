struct Entry {
    name: String,
    nums: Vec<i64>
}

struct Holder {
    entries: HashMap<String, Entry>,
    queue: Deque<String>
}

fn make_entry(label: String, base: i64) -> Entry {
    let mut v = vec_new::<i64>();
    v.push(base);
    v.push(base + 1);
    v.push(base + 2);
    return Entry { name: label, nums: v };
}

fn main() -> i32 {
    // HashMap<String, String>: growth, overwrite, removal, clone vectors, clear.
    let mut names = hash_map_with_capacity::<String, String>(2);
    let mut i: i64 = 0;
    while i < 200 {
        let key = format("key-{}", i);
        let val = format("val-{}", i * 2);
        if !names.insert(key, val) {
            println("map-new-flag");
        }
        i += 1;
    }
    println(names.len());
    i = 0;
    while i < 200 {
        if i % 2 == 0 {
            let key = format("key-{}", i);
            let val = format("new-{}", i);
            if names.insert(key, val) {
                println("map-overwrite-flag");
            }
        }
        i += 1;
    }
    println(names.get_or(format("key-0"), string_from("miss")));
    println(names.get_or(format("key-1"), string_from("miss")));
    println(names.get_or(format("key-199"), string_from("miss")));
    println(names.get_or(format("missing"), string_from("fallback")));
    println(names.contains(format("key-42")));
    println(names.remove_or(format("key-42"), string_from("gone")));
    println(names.remove_or(format("key-42"), string_from("gone")));
    println(names.len());
    let saved_keys = names.keys_to_vec();
    println(saved_keys.len());
    names.clear();
    println(names.len());
    let mut key_chars: i64 = 0;
    i = 0;
    while i < saved_keys.len() as i64 {
        key_chars += saved_keys[i as usize].len() as i64;
        i += 1;
    }
    println(key_chars);
    names.clear();

    // HashMap<String, Vec<i64>>: owned values, deep clones, defaults, scope drop.
    let mut buckets = hash_map_new::<String, Vec<i64>>();
    i = 0;
    while i < 80 {
        let mut v = vec_new::<i64>();
        v.push(i);
        v.push(i * 10);
        buckets.insert(format("b-{}", i), v);
        i += 1;
    }
    println(buckets.len());
    let saved_vals = buckets.values_to_vec();
    println(saved_vals.len());
    buckets.remove_or(format("b-0"), vec_new::<i64>());
    buckets.clear();
    let mut vec_count: i64 = 0;
    let mut vec_sum: i64 = 0;
    i = 0;
    while i < saved_vals.len() as i64 {
        let cur = saved_vals[i as usize].len() as i64;
        vec_count += cur;
        let mut j: i64 = 0;
        while j < cur {
            vec_sum += saved_vals[i as usize][j as usize];
            j += 1;
        }
        i += 1;
    }
    println(vec_count);
    println(vec_sum);

    let mut vm = hash_map_new::<String, Vec<i64>>();
    let mut orig = vec_new::<i64>();
    orig.push(1);
    orig.push(2);
    vm.insert(string_from("v"), orig);
    let mut got = vm.get_or(string_from("v"), vec_new::<i64>());
    got.push(99);
    println(got.len());
    println(got[0]);
    println(got[2]);
    let still = vm.get_or(string_from("v"), vec_new::<i64>());
    println(still.len());
    println(still[1]);
    let mut def = vec_new::<i64>();
    def.push(7);
    def.push(8);
    let moved_def = vm.get_or(string_from("absent"), def);
    println(moved_def.len());
    println(moved_def[0]);
    let rem = vm.remove_or(string_from("v"), vec_new::<i64>());
    println(rem[1]);
    vm.insert(string_from("v"), rem);
    println(vm.get_or(string_from("v"), vec_new::<i64>()).len());

    {
        let mut scoped = hash_map_new::<String, Vec<i64>>();
        let mut sv = vec_new::<i64>();
        sv.push(5);
        scoped.insert(format("scoped-{}", 1), sv);
        let mut sv2 = vec_new::<i64>();
        sv2.push(6);
        scoped.insert(string_from("scoped-two"), sv2);
        println(scoped.len());
    }
    println("map-scope-dropped");

    // HashMap<String, struct>: owned keys and struct values with nested Vec fields.
    let mut em = hash_map_new::<String, Entry>();
    em.insert(string_from("a"), make_entry(string_from("alpha"), 10));
    em.insert(string_from("b"), make_entry(string_from("beta"), 20));
    em.insert(string_from("a"), make_entry(string_from("alpha2"), 30));
    let ge = em.get_or(string_from("a"), make_entry(string_from("def"), 0));
    println(ge.name);
    println(ge.nums[2]);
    let re = em.remove_or(string_from("b"), make_entry(string_from("def"), 0));
    println(re.name);
    println(re.nums.len());
    let ev = em.values_to_vec();
    println(ev.len());
    em.clear();
    println(ev[0].name);
    println(ev[0].nums[0]);

    // HashMap<String, Bytes> uses the generated clone callback.
    let mut bm = hash_map_new::<String, Bytes>();
    bm.insert(string_from("payload"), bytes_from_str("abc"));
    let bb = bm.get_or(string_from("payload"), bytes_new());
    println(bb.len());
    println(bb.get(1));
    bm.clear();

    // Deque<String>: wraparound, growth, clone accessors, to_vec independence.
    let mut ds = deque_with_capacity::<String>(2);
    i = 0;
    while i < 60 {
        ds.push_back(format("s{}", i));
        i += 1;
    }
    println(ds.len());
    let mut popped_chars: i64 = 0;
    i = 0;
    while i < 45 {
        let p = ds.pop_front_or(string_from("def"));
        popped_chars += p.len() as i64;
        i += 1;
    }
    println(popped_chars);
    i = 0;
    while i < 20 {
        ds.push_front(format("f{}", i));
        i += 1;
    }
    println(ds.len());
    println(ds.front_or(string_from("x")));
    println(ds.back_or(string_from("x")));
    println(ds.get(0));
    println(ds.get(19));
    println(ds.get(20));
    println(ds.get(34));
    let mut dg = ds.get(1);
    dg.push_str("-clone");
    println(dg);
    println(ds.get(1));
    let dv_saved = ds.to_vec();
    println(dv_saved.len());
    let mut back_chars: i64 = 0;
    i = 0;
    while i < 15 {
        let b = ds.pop_back_or(string_from("x"));
        back_chars += b.len() as i64;
        i += 1;
    }
    println(back_chars);
    ds.clear();
    println(ds.len());
    println(dv_saved.len());
    println(dv_saved[34]);

    // Wrapped ring growth with owned elements (linearise and move without cloning).
    let mut wrap = deque_with_capacity::<String>(2);
    i = 0;
    while i < 40 {
        wrap.push_back(format("b{}", i));
        i += 1;
    }
    i = 0;
    while i < 40 {
        wrap.push_front(format("f{}", i));
        i += 1;
    }
    println(wrap.len());
    println(wrap.front_or(string_from("x")));
    println(wrap.back_or(string_from("x")));
    let mut wrap_chars: i64 = 0;
    while !wrap.is_empty() {
        let w = wrap.pop_front_or(string_from("x"));
        wrap_chars += w.len() as i64;
    }
    println(wrap_chars);

    // Deque<Vec<i64>>: deep clone on get/front/to_vec, default handling.
    let mut dv = deque_new::<Vec<i64>>();
    i = 0;
    while i < 30 {
        let mut v = vec_new::<i64>();
        v.push(i);
        v.push(i * 2);
        dv.push_back(v);
        i += 1;
    }
    println(dv.len());
    let mut fv = dv.front_or(vec_new::<i64>());
    fv.push(99);
    println(fv.len());
    println(fv[2]);
    println(dv.front_or(vec_new::<i64>()).len());
    let dgv = dv.get(5);
    println(dgv[0]);
    println(dgv[1]);
    let all = dv.to_vec();
    println(all.len());
    dv.clear();
    println(all[29][0]);
    println(all[29][1]);
    let mut dd = vec_new::<i64>();
    dd.push(77);
    let dp = dv.pop_front_or(dd);
    println(dp.len());
    println(dp[0]);
    println(dv.to_vec().len());

    // Deque<Entry>: struct elements with nested owned fields.
    let mut de = deque_new::<Entry>();
    de.push_back(make_entry(string_from("one"), 1));
    de.push_front(make_entry(string_from("two"), 10));
    println(de.len());
    let fe = de.front_or(make_entry(string_from("def"), 0));
    println(fe.name);
    println(fe.nums[2]);
    let gee = de.get(1);
    println(gee.name);
    println(gee.nums[0]);
    let ve = de.to_vec();
    println(ve.len());
    println(ve[0].name);
    println(ve[1].nums[1]);
    let pe = de.pop_back_or(make_entry(string_from("def"), 0));
    println(pe.name);
    println(pe.nums[2]);
    de.push_front(make_entry(string_from("front"), 5));
    let x1 = de.pop_front_or(make_entry(string_from("def"), 0));
    println(x1.name);
    let x2 = de.pop_front_or(make_entry(string_from("def"), 0));
    println(x2.name);
    let x3 = de.pop_front_or(make_entry(string_from("empty"), 0));
    println(x3.name);
    println(x3.nums.len());
    de.clear();
    println(de.len());
    println(ve[0].nums[0]);

    // LinkedList<String>: arena recycling and cloned accessors.
    let mut ls = linked_list_new::<String>();
    i = 0;
    while i < 100 {
        if i % 2 == 0 {
            ls.push_back(format("l{}", i));
        } else {
            ls.push_front(format("l{}", i));
        }
        i += 1;
    }
    println(ls.len());
    println(ls.front_or(string_from("x")));
    println(ls.back_or(string_from("x")));
    let mut lpop_chars: i64 = 0;
    i = 0;
    while i < 30 {
        let a = ls.pop_front_or(string_from("x"));
        lpop_chars += a.len() as i64;
        let b = ls.pop_back_or(string_from("x"));
        lpop_chars += b.len() as i64;
        i += 1;
    }
    println(lpop_chars);
    let ls_front = ls.front_or(string_from("x"));
    let mut ls_copy = ls_front;
    ls_copy.push_str("-copy");
    println(ls_copy);
    println(ls.front_or(string_from("x")));
    let ls_saved = ls.to_vec();
    println(ls_saved.len());
    ls.clear();
    println(ls.len());
    println(ls_saved[0].len());
    i = 0;
    while i < 70 {
        ls.push_back(format("r{}", i));
        i += 1;
    }
    println(ls.len());
    println(ls.front_or(string_from("x")));
    ls.clear();

    // LinkedList<Vec<i64>>: node blocks, deep clone, clear and reuse.
    let mut lv = linked_list_new::<Vec<i64>>();
    i = 0;
    while i < 90 {
        let mut v = vec_new::<i64>();
        v.push(i);
        v.push(i + 100);
        lv.push_back(v);
        i += 1;
    }
    println(lv.len());
    let mut lfv = lv.front_or(vec_new::<i64>());
    lfv.push(55);
    println(lfv.len());
    println(lfv[2]);
    println(lv.front_or(vec_new::<i64>()).len());
    let lall = lv.to_vec();
    println(lall.len());
    lv.clear();
    println(lall[89][0]);
    println(lall[89][1]);
    let lpv = lv.pop_back_or(vec_new::<i64>());
    println(lpv.len());
    let mut lreuse = vec_new::<i64>();
    lreuse.push(123);
    lv.push_back(lreuse);
    println(lv.back_or(vec_new::<i64>()).len());
    lv.clear();

    // LinkedList<Entry>: struct elements with nested owned fields.
    let mut le = linked_list_new::<Entry>();
    le.push_back(make_entry(string_from("l-one"), 1));
    le.push_front(make_entry(string_from("l-two"), 10));
    println(le.len());
    let lfe = le.front_or(make_entry(string_from("def"), 0));
    println(lfe.name);
    println(lfe.nums[2]);
    let lve = le.to_vec();
    println(lve.len());
    println(lve[1].name);
    let lpe = le.pop_back_or(make_entry(string_from("def"), 0));
    println(lpe.name);
    println(lpe.nums[2]);
    le.clear();
    println(le.len());
    println(lve[0].nums[0]);

    // Scope drop of collections nested inside a struct.
    {
        let mut holder = Holder {
            entries: hash_map_new::<String, Entry>(),
            queue: deque_new::<String>()
        };
        holder.entries.insert(string_from("h"), make_entry(string_from("held"), 4));
        holder.queue.push_back(string_from("queued"));
        println(holder.entries.len());
        println(holder.queue.len());
    }
    println("scope-dropped");
    return 0;
}

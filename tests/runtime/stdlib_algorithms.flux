fn main() -> i32 {
    // Stable sort on arrays and vectors, signed integers.
    let mut a: [i64; 10] = [5, -2, 9, 0, 5, -2, 17, 3, 0, -8];
    sort(&mut a);
    let mut ok = true;
    let mut i: usize = 0;
    while i < 10 {
        if i > 0 && a[i - 1] > a[i] {
            ok = false;
        }
        i += 1;
    }
    println(ok);
    println(a[0]);
    println(a[1]);
    println(a[9]);
    let mut v = vec_new::<i64>();
    let data: [i64; 7] = [4, 4, 1, 3, 2, 3, 9];
    let mut j: usize = 0;
    while j < 7 {
        v.push(data[j]);
        j += 1;
    }
    sort(&mut v);
    println(v.len());
    println(v[0]);
    println(v[1]);
    println(v[2]);
    println(v[6]);
    let mut v2 = vec_new::<i64>();
    j = 0;
    while j < 7 {
        v2.push(data[j]);
        j += 1;
    }
    sort_unstable(&mut v2);
    println(v2[0]);
    println(v2[1]);
    println(v2[6]);

    // Unsigned and 32-bit sorts.
    let mut ua: [u64; 6] = [18446744073709551615, 0, 9223372036854775808, 1, 42, 42];
    sort(&mut ua);
    println(ua[0]);
    println(ua[1]);
    println(ua[2]);
    println(ua[5]);
    let mut ia: [i32; 5] = [7, -1, 0, -100, 7];
    sort_unstable(&mut ia);
    println(ia[0]);
    println(ia[1]);
    println(ia[4]);
    let mut usa: [usize; 4] = [9, 2, 8, 2];
    sort(&mut usa);
    println(usa[0]);
    println(usa[1]);
    println(usa[3]);

    // Floating point sorting: signed zero compares equal, NaN sorts last.
    let mut fa: [f64; 7] = [3.5, -0.0, 1.0, 0.0, -2.0, 3.5, 2.0];
    sort(&mut fa);
    println(fa[0]);
    println(fa[1]);
    println(fa[6]);
    let z: f64 = 0.0;
    let nan: f64 = z / z;
    let mut fv = vec_new::<f64>();
    fv.push(4.0);
    fv.push(nan);
    fv.push(-1.0);
    fv.push(nan);
    fv.push(0.0);
    fv.push(-0.0);
    fv.push(2.0);
    sort(&mut fv);
    println(fv[0]);
    println(fv[1]);
    println(fv[2]);
    println(fv[3]);
    println(fv[4]);
    println(fv[5]);
    println(fv[6] != fv[6]);
    let mut fv2 = vec_new::<f64>();
    fv2.push(2.5);
    fv2.push(nan);
    fv2.push(-3.0);
    fv2.push(2.5);
    sort_unstable(&mut fv2);
    println(fv2[0]);
    println(fv2[3] != fv2[3]);
    let mut f32v = vec_new::<f32>();
    f32v.push(1.5);
    f32v.push(-2.5);
    f32v.push(0.5);
    f32v.push(1.5);
    sort(&mut f32v);
    println(f32v[0]);
    println(f32v[3]);
    let mut big = vec_with_capacity::<i64>(300);
    let mut x: usize = 0;
    while x < 300 {
        // Deterministic pseudo-random sequence with many duplicates.
        let val: i64 = (((x * 1103515245 + 12345) % 97) as i64) - 48;
        big.push(val);
        x += 1;
    }
    sort_unstable(&mut big);
    let mut sorted = true;
    x = 1;
    while x < big.len() {
        if big[x - 1] > big[x] {
            sorted = false;
        }
        x += 1;
    }
    println(sorted);
    println(big[0]);
    println(big[299]);

    // Binary search: hits, misses, edges, floats, NaN, arrays, vectors.
    let mut bs: [i64; 6] = [-10, -3, 0, 4, 9, 100];
    println(binary_search(&bs, -10));
    println(binary_search(&bs, 100));
    println(binary_search(&bs, 4));
    println(binary_search(&bs, 5));
    println(binary_search(&bs, -11));
    println(binary_search(&bs, 101));
    let mut empt = vec_new::<i64>();
    println(binary_search(&empt, 1));
    let mut dup = vec_new::<i64>();
    dup.push(1);
    dup.push(2);
    dup.push(2);
    dup.push(2);
    dup.push(5);
    let idx = binary_search(&dup, 2);
    println(idx >= 1 && idx <= 3);
    let mut bf = vec_new::<f64>();
    bf.push(-2.5);
    bf.push(0.0);
    bf.push(1.5);
    bf.push(4.0);
    println(binary_search(&bf, 1.5));
    println(binary_search(&bf, 2.0));
    let mut nanv = vec_new::<f64>();
    nanv.push(1.0);
    nanv.push(nan);
    nanv.push(nan);
    let nidx = binary_search(&nanv, nan);
    println(nidx >= 1 && nidx <= 2);

    // Deduplication of adjacent equal values.
    let mut dd = vec_new::<i64>();
    let dvals: [i64; 11] = [1, 1, 2, 2, 2, 3, 1, 1, 5, 5, 5];
    j = 0;
    while j < 11 {
        dd.push(dvals[j]);
        j += 1;
    }
    let removed_dedup = dedup(&mut dd);
    println(removed_dedup);
    println(dd.len());
    println(dd[0]);
    println(dd[1]);
    println(dd[2]);
    println(dd[3]);
    println(dd[4]);
    let mut de = vec_new::<i64>();
    println(dedup(&mut de));
    de.push(8);
    println(dedup(&mut de));
    let mut df = vec_new::<f64>();
    df.push(-0.0);
    df.push(0.0);
    df.push(nan);
    df.push(nan);
    df.push(1.0);
    println(dedup(&mut df));
    println(df.len());

    // Vec memory-management helpers.
    let mut vv = vec_with_capacity::<i64>(2);
    println(vv.capacity() >= 2);
    println(vv.is_empty());
    vv.reserve(20);
    let cap_before = vv.capacity();
    println(cap_before >= 20);
    for k in 0..10 {
        vv.push(k * 10);
    }
    println(vv.len());
    println(vv.pop_or(-1));
    println(vv.pop_or(-1));
    println(vv.len());
    vv.insert(0, 999);
    println(vv[0]);
    println(vv.len());
    vv.insert(vv.len(), 888);
    println(vv[vv.len() - 1]);
    println(vv.remove(0));
    println(vv.remove(0));
    println(vv[0]);
    println(vv.swap_remove(0));
    println(vv.len());
    vv.truncate(3);
    println(vv.len());
    println(vv[vv.len() - 1]);
    vv.truncate(100);
    println(vv.len());
    vv.shrink_to_fit();
    println(vv.capacity() >= vv.len());
    vv.clear();
    println(vv.is_empty());
    println(vv.pop_or(-7));
    let mut ve = vec_new::<i64>();
    println(ve.pop_or(5));
    ve.push(1);
    ve.reserve(100);
    println(ve.capacity() >= 100);
    ve.shrink_to_fit();
    println(ve.capacity() >= 1);

    // String capacity management.
    let mut s = string_new();
    println(s.is_empty());
    s.reserve(32);
    let scap = s.capacity();
    println(scap >= 32);
    s.push_str("hello");
    s.push_str(" ");
    s.push_str("world");
    println(s.len());
    println(s);
    s.clear();
    println(s.len());
    println(s.is_empty());
    let scap2 = s.capacity();
    println(scap2 >= scap);
    s.push_str("x");
    s.shrink_to_fit();
    println(s.len());
    println(s.capacity() >= 1);
    println(s);

    // Bytes, RLE encode/decode, and CRC32 known vectors.
    let b1 = bytes_from_str("123456789");
    println(b1.len());
    println(b1.get(0));
    println(b1.get(8));
    println(crc32(&b1));
    let empty = bytes_new();
    println(crc32(&empty));
    let e1 = rle_encode(&empty);
    println(e1.len());
    let d1 = rle_decode(&e1);
    println(d1.len());
    let text = bytes_from_str("aaabbbbccdddddddddde");
    let enc = rle_encode(&text);
    println(enc.len());
    println(enc.get(0));
    println(enc.get(1));
    println(enc.get(2));
    println(enc.get(3));
    let dec = rle_decode(&enc);
    println(dec.len());
    let mut bytes_ok = dec.len() == text.len();
    let mut bi: usize = 0;
    while bi < dec.len() {
        if dec.get(bi) != text.get(bi) {
            bytes_ok = false;
        }
        bi += 1;
    }
    println(bytes_ok);
    // Long run: 600 identical bytes become 3 blocks of 255, 255, 90.
    let mut run = bytes_with_capacity(16);
    let mut r: usize = 0;
    while r < 600 {
        run.push_byte(65);
        r += 1;
    }
    let renc = rle_encode(&run);
    println(renc.len());
    println(renc.get(0));
    println(renc.get(2));
    println(renc.get(4));
    let rdec = rle_decode(&renc);
    println(rdec.len());
    let mut run_ok = rdec.len() == 600;
    bi = 0;
    while bi < rdec.len() {
        if rdec.get(bi) != 65 {
            run_ok = false;
        }
        bi += 1;
    }
    println(run_ok);
    println(crc32(&text));

    // Hashing determinism.
    let h1 = hash_i64(12345);
    let h2 = hash_i64(12345);
    let h3 = hash_i64(12346);
    println(h1 == h2);
    println(h1 != h3);
    println(h1 != 0);
    println(hash_str("hello") == hash_str("hello"));
    println(hash_str("hello") != hash_str("hellp"));
    println(hash_str("") != 0);

    // Large stable sorts (> 16 elements) exercise the radix path for every
    // integer width, with duplicates and signed/unsigned boundaries.
    let mut ri: usize = 0;
    let imax: i64 = 9223372036854775807;
    let imin: i64 = -imax - 1;
    let mut r64 = vec_with_capacity::<i64>(4098);
    r64.push(imax);
    r64.push(imin);
    ri = 1;
    while ri <= 4096 {
        r64.push(((ri % 1009) as i64) - 500);
        ri += 1;
    }
    sort(&mut r64);
    let mut ok64 = r64.len() == 4098 && r64[0] == imin && r64[4097] == imax;
    ri = 1;
    while ri < r64.len() {
        if r64[ri - 1] > r64[ri] {
            ok64 = false;
        }
        ri += 1;
    }
    println(ok64);

    let i32max: i32 = 2147483647;
    let i32min: i32 = -i32max - 1;
    let mut r32 = vec_with_capacity::<i32>(4098);
    r32.push(i32max);
    r32.push(i32min);
    ri = 1;
    while ri <= 4096 {
        r32.push(((ri % 1009) as i32) - 500);
        ri += 1;
    }
    sort(&mut r32);
    let mut ok32 = r32.len() == 4098 && r32[0] == i32min && r32[4097] == i32max;
    ri = 1;
    while ri < r32.len() {
        if r32[ri - 1] > r32[ri] {
            ok32 = false;
        }
        ri += 1;
    }
    println(ok32);

    let mut ru64 = vec_with_capacity::<u64>(4098);
    ru64.push(18446744073709551615);
    ru64.push(0);
    ri = 1;
    while ri <= 4096 {
        ru64.push((ri % 1009) as u64);
        ri += 1;
    }
    sort(&mut ru64);
    let mut oku64 = ru64.len() == 4098 && ru64[0] == 0 && ru64[4097] == 18446744073709551615;
    ri = 1;
    while ri < ru64.len() {
        if ru64[ri - 1] > ru64[ri] {
            oku64 = false;
        }
        ri += 1;
    }
    println(oku64);

    let usmax: usize = 18446744073709551615;
    let mut rus = vec_with_capacity::<usize>(4098);
    rus.push(usmax);
    rus.push(0);
    ri = 1;
    while ri <= 4096 {
        rus.push((ri % 1009) as usize);
        ri += 1;
    }
    sort(&mut rus);
    let mut okus = rus.len() == 4098 && rus[0] == 0 && rus[4097] == usmax;
    ri = 1;
    while ri < rus.len() {
        if rus[ri - 1] > rus[ri] {
            okus = false;
        }
        ri += 1;
    }
    println(okus);
    return 0;
}

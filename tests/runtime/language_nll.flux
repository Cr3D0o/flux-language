struct Point {
    x: i64,
    y: i64,
}

impl Point {
    fn add_read(&mut self, v: i64) -> i64 {
        self.x += v;
        return self.x;
    }
}

enum Packet {
    Empty,
    Value(i64),
}

fn touch(r: &i64) -> i64 {
    return 0;
}

fn bump_one(r: &i64) -> i64 {
    return 1;
}

fn bump_i(p: &mut Point, v: i64) -> i64 {
    p.x = p.x + v;
    return p.x;
}

fn push_and_index(v: &mut Vec<i64>) -> i64 {
    v.push(42);
    return 1;
}

fn early_loop() -> i64 {
    let mut x: i64 = 1;
    let r = &x;
    loop {
        let t = touch(r);
        x = 2;
        return x + t;
    }
    return 0;
}

fn read_point(p: &Point) -> i64 {
    return p.x + p.y;
}

fn bump(p: &mut Point) {
    p.x += 1;
}

fn pair_num(a: i64, b: &mut i64) -> i64 {
    return 0;
}

fn str_len(r: &String) -> usize {
    return r.len();
}

fn main() -> i32 {
    // Last use of a reference ends the loan before a later mutation.
    let mut x: i64 = 1;
    let rx = &x;
    let a = touch(rx);
    x = 2;
    println(x + a);

    // A reference used only in an assignment RHS ends before the assignment.
    let mut y: i64 = 10;
    let ry = &y;
    y = touch(ry) + 20;
    println(y);

    // A copied shared reference keeps the loan alive until the copy's last use.
    let mut z: i64 = 1;
    let rz = &z;
    let qz = rz;
    let b = touch(qz);
    z = 5;
    println(z + b);

    // A branch may mutate after the reference's last use inside that branch.
    let mut w: i64 = 1;
    let rw = &w;
    let v = if true {
        let t = touch(rw);
        w = 7;
        t + 1
    } else {
        0
    };
    println(w + v);

    // While-loop reference stays live through the loop and ends after it.
    let mut u: i64 = 3;
    let ru = &u;
    let mut n = 0;
    while n < 2 {
        n += touch(ru) + 1;
    }
    u = 11;
    println(u + n);

    // For-loop reference stays live through the loop and ends after it.
    let mut m: i64 = 2;
    let rm = &m;
    let mut count = 0;
    for i in 0..3 {
        count += touch(rm) + 1;
    }
    m = 9;
    println(m + count);

    // Sequential mutable borrows of the same struct.
    let mut p = Point { x: 1, y: 10 };
    let pa = &mut p;
    bump(pa);
    let pb = &mut p;
    bump(pb);
    println(read_point(&p));

    // Move an owned value after the shared reference's last use.
    let s = "abcdef".to_string();
    let sr = &s;
    let len = str_len(sr);
    let moved = s;
    println(len);
    println(moved.len());

    // A borrow in a for-range bound ends before the loop body runs.
    let mut k: i64 = 0;
    let rk = &k;
    for i in 0..touch(rk) {
        k += 1;
    }
    println(k);

    // A non-reference argument releases a last-used reference before the next
    // argument mutably borrows the same place.
    let mut t: i64 = 4;
    let rt = &t;
    let pv = pair_num(touch(rt), &mut t);
    t = 8;
    println(t + pv);

    // A reference that is never used does not keep its loan alive in a loop.
    let mut c: i64 = 1;
    let rc = &c;
    loop {
        c = 6;
        break;
    }
    println(c);

    // A borrowed match keeps its loan through patterns and guards, then releases it.
    let mut packet = Packet::Value(5);
    let pr = &packet;
    let matched = match pr {
        Packet::Value(n) => n,
        Packet::Empty => 0,
    };
    packet = Packet::Value(9);
    let pr2 = &packet;
    let matched2 = match pr2 {
        Packet::Value(n) => n,
        Packet::Empty => 0,
    };
    println(matched);
    println(matched2);

    // A reference used only in an if condition ends before the body mutates.
    let mut cx: i64 = 1;
    let rcx = &cx;
    if touch(rcx) == 0 {
        cx = 4;
    }
    println(cx);

    // Short-circuit left-hand reference use ends before the right-hand block.
    let mut sx: i64 = 1;
    let rsx = &sx;
    let flag = touch(rsx) == 0 && {
        sx = 3;
        true
    };
    if flag {
        println(sx);
    }

    // Non-block match arms prune loans that are dead on that path.
    let mut mp = Point { x: 1, y: 2 };
    let rmp = &mp;
    let mv = match true {
        true => bump_i(&mut mp, 4),
        false => read_point(rmp),
    };
    println(mp.x);
    println(mv);

    // A break exits the loop, so code before it does not carry a backedge loan.
    let mut lb: i64 = 1;
    let rlb = &lb;
    loop {
        let t = touch(rlb);
        lb = 2;
        break;
    }
    println(lb);

    // A while condition reference ends before a breaking body mutation.
    let mut wb: i64 = 5;
    let rwb = &wb;
    while touch(rwb) == 0 {
        wb = 6;
        break;
    }
    println(wb);

    // Return exits the loop and function; no backedge keeps the loan alive.
    println(early_loop());

    // A simple method receiver is protected while a last-used reference arg ends.
    let mut tp = Point { x: 1, y: 2 };
    let rtp = &tp.x;
    let tv = tp.add_read(bump_one(rtp));
    println(tp.x);
    println(tv);

    // Nested read/mutate builtin methods on a stable receiver stay valid.
    let mut nv = vec_with_capacity::<i64>(3);
    nv.push(7);
    nv.push(8);
    nv.push(nv.pop_or(0));
    nv.push(nv.len() as i64);
    println(nv.len());

    // The index expression runs before the base storage pointer is loaded.
    let mut iv = vec_with_capacity::<i64>(1);
    iv.push(7);
    let ix = iv[push_and_index(&mut iv)];
    println(ix);

    // Moving an &mut alias transfers the loan; an unused &mut borrow ends.
    let mut ap = Point { x: 1, y: 2 };
    let ma = &mut ap;
    let mb = ma;
    bump(mb);
    println(ap.x);
    let mut unused: i64 = 1;
    let _um = &mut unused;
    unused = 2;
    println(unused);

    // Continue jumps to the loop header and releases the loan after the loop.
    let mut lc: i64 = 1;
    let rlc = &lc;
    let mut li = 0;
    while li < 2 {
        let t = touch(rlc);
        li += 1;
        continue;
    }
    lc = 7;
    println(lc);
    return 0;
}

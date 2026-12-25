struct Counter {
    n: i64,
    step: i64,
}

impl Counter {
    fn apply(&self, f: fn(i64) -> i64) -> i64 {
        return f(self.n) + f(self.step);
    }
}

fn apply_fn(f: fn(i64) -> i64, x: i64) -> i64 {
    return f(x);
}

fn apply_generic<F>(f: F, x: i64) -> i64 {
    return f(x);
}

fn make_adder(n: i64) -> fn(i64) -> i64 {
    let g = move |x: i64| x + n;
    return g;
}

fn make_len(s: String) -> fn() -> usize {
    let g = move || s.len();
    return g;
}

fn wrap_fn(f: fn(i64) -> i64) -> fn(i64) -> i64 {
    let g = move |x: i64| f(x) * 2;
    return g;
}

fn ref_closure_len(s: &String) -> usize {
    let f = || s.len();
    return f();
}

fn ref_closure_push(v: &mut Vec<i64>) -> usize {
    let mut f = || {
        v.push(7);
        v.push(9);
        v.len()
    };
    return f();
}

fn main() -> i32 {
    let base = 20;
    let add_base = |x| x + base;
    println(add_base(5));

    let mut total = 1;
    let mut accumulate = |x: i64| {
        total += x;
        total
    };
    println(accumulate(4));
    println(accumulate(6));
    println(total);

    let copied = 3;
    let times = move |x: i64| x * copied;
    println(times(4) + times(5));

    let s = string_from("hello");
    let take = move || s.len();
    println(take());

    let block = |x: i64| -> i64 {
        if x > 0 {
            return x * 2;
        }
        return -1;
    };
    println(block(6));
    println(block(-1));

    println(apply_fn(|x| x * 3, 7));
    println(apply_generic(add_base, 2));
    println(apply_generic(|x| x - 1, 10));

    let adder = make_adder(100);
    println(adder(23));

    let len_fn = make_len(string_from("abcd"));
    println(len_fn() + len_fn());

    let doubler = wrap_fn(move |x| x + 1);
    println(doubler(4));

    let p = Counter { n: 2, step: 5 };
    println(p.apply(|x| x + base));

    println((|x| x * 5)(6));

    let text = string_from("xyz");
    println(ref_closure_len(&text));
    let mut nums = vec_new::<i64>();
    println(ref_closure_push(&mut nums));
    println(nums[0] + nums[1]);

    let owners = string_from("owned");
    let fin = move || owners.len();
    println(fin());

    let mut calls = vec_new::<fn() -> i64>();
    calls.push(move || 10);
    calls.push(move || 20);
    println((calls[0])() + (calls[1])());

    let br_s = string_from("branch");
    let br_f = move || br_s.len();
    let br_g = if true { br_f } else { br_f };
    println(br_g());
    let br_t = string_from("xy");
    let br_r = if false { br_t } else { br_t };
    println(br_r.len());
    0
}

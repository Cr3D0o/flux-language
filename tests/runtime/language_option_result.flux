enum Color { Red, Green, Blue }

mod outcomes {
    pub fn half(x: i64) -> Result<i64, String> {
        if x % 2 != 0 {
            return Result::Err(string_from("odd"));
        }
        return Result::Ok(x / 2);
    }
    pub fn positive(x: i64) -> Option<i64> {
        if x > 0 {
            return Option::Some(x);
        }
        return Option::None;
    }
    pub fn use_half(x: i64) -> Result<i64, String> {
        let v = half(x)?;
        return Result::Ok(v + 1);
    }
    pub fn use_positive(x: i64) -> Option<i64> {
        let v = positive(x)?;
        return Option::Some(v + 2);
    }
}

fn parse_pos(x: i64) -> Result<i64, String> {
    if x < 0 {
        return Result::Err(string_from("neg"));
    }
    return Result::Ok(x);
}

fn add_one(x: i64) -> Result<i64, String> {
    let v = parse_pos(x)?;
    return Result::Ok(v + 1);
}

fn opt_some(x: i64) -> Option<i64> {
    if x > 0 {
        return Option::Some(x);
    }
    return Option::None;
}

fn opt_double(x: i64) -> Option<i64> {
    let v = opt_some(x)?;
    return Option::Some(v * 2);
}

fn ctor_ok(x: i64) -> Result<i64, String> {
    let v = Result::Ok(x)?;
    return Result::Ok(v + 1);
}

fn ctor_none() -> Option<i64> {
    let v = Option::None?;
    return Option::Some(v + 1);
}

fn check_nonneg(x: i64) -> Result<(), String> {
    if x < 0 {
        return Result::Err(string_from("negative-unit"));
    }
    return Result::Ok(());
}

fn unit_query(x: i64) -> Result<i64, String> {
    check_nonneg(x)?;
    return Result::Ok(x + 10);
}

fn make_fail(tag: i64) -> Result<(), String> {
    let scratch = string_from("scratch-local");
    if tag < 0 {
        return Result::Err(format("err-{}", tag));
    }
    let keep = scratch.len() as i64;
    if keep < 0 {
        return Result::Ok(());
    }
    return Result::Ok(());
}

fn propagate_cleanup(x: i64) -> Result<i64, String> {
    let keep = string_from("outer-owned");
    make_fail(x)?;
    return Result::Ok(keep.len() as i64);
}

fn option_owned(n: i64) -> Option<String> {
    let owned = string_from("owned-opt");
    if n < 0 {
        return Option::None;
    }
    let got = Option::Some(string_from("payload"))?;
    return Option::Some(format("{}-{}-{}", owned, got, n));
}

fn mismatched_success_ok() -> Result<i64, String> {
    let r: Result<String, String> = Result::Ok(string_from("moved-ok"));
    let s = r?;
    return Result::Ok(s.len() as i64);
}

fn mismatched_success_opt(ok: bool) -> Option<i64> {
    let r: Option<String> = if ok {
        Option::Some(string_from("moved-opt"))
    } else {
        Option::None
    };
    let s = r?;
    return Option::Some(s.len() as i64);
}

fn fail_code(n: i64) -> Result<i64, i64> {
    if n < 0 {
        return Result::Err(n);
    }
    return Result::Ok(n);
}

fn wrap_code(n: i64) -> Result<i64, i64> {
    let v = fail_code(n)?;
    return Result::Ok(v + 1);
}

fn opt_unit_query(x: i64) -> Option<i64> {
    let u: Option<()> = if x > 0 { Option::Some(()) } else { Option::None };
    u?;
    return Option::Some(x + 1);
}

fn copy_option(ok: bool) -> Option<i64> {
    let r: Option<i64> = if ok { Option::Some(3) } else { Option::None };
    let v = r?;
    let n = match r { Option::Some(x) => x, Option::None => 0 };
    return Option::Some(v + n);
}

fn ctor_unit_mismatch() -> Result<i64, String> {
    Result::Ok(())?;
    return Result::Ok(5);
}

fn ctor_option_unit_mismatch() -> Option<i64> {
    Option::Some(())?;
    return Option::Some(6);
}

fn ctor_ok_string_mismatch() -> Result<i64, String> {
    let s = Result::Ok(string_from("ok-string"))?;
    return Result::Ok(s.len() as i64);
}

fn ctor_err_var(n: i64) -> Result<i64, String> {
    let msg = string_from("err-var");
    let v = Result::Err(msg)?;
    return Result::Ok(v + n);
}

fn ctor_literal_ctx() -> Option<u64> {
    let v = Option::Some(5)?;
    return Option::Some(v + 1);
}

fn check_big(x: i64) -> Result<bool, String> {
    let v = parse_pos(x)?;
    return Result::Ok(v > 2);
}

fn conditional(x: i64) -> Result<i64, String> {
    if check_big(x)? {
        return Result::Ok(1);
    }
    return Result::Ok(0);
}

fn explicit_result(x: i64) -> Result<i64, String> {
    let v = Result::<i64, String>::Ok(x)?;
    return Result::Ok(v + 1);
}

fn explicit_option(x: i64) -> Option<i64> {
    let v = Option::<i64>::Some(x)?;
    return Option::Some(v + 2);
}

fn loop_sum(n: i64) -> Result<i64, String> {
    let mut sum: i64 = 0;
    let mut i: i64 = 0;
    while i < n {
        sum += parse_pos(i)?;
        i += 1;
    }
    return Result::Ok(sum);
}

fn loop_fail(n: i64) -> Result<i64, String> {
    let mut sum: i64 = 0;
    let mut i: i64 = -2;
    while i < n {
        sum += parse_pos(i)?;
        i += 1;
    }
    return Result::Ok(sum);
}

struct Checked { base: i64 }

impl Checked {
    fn run(&self, x: i64) -> Result<i64, String> {
        let v = parse_pos(x)?;
        return Result::Ok(v + self.base);
    }
}

async fn async_check(x: i64) -> Result<(), String> {
    if x < 0 {
        return Result::Err(string_from("async-neg"));
    }
    return Result::Ok(());
}

async fn async_run(x: i64) -> Result<i64, String> {
    async_check(x).await?;
    return Result::Ok(x * 2);
}

fn main() -> i32 {
    let a: Option<i64> = Option::Some(7);
    println(match a { Option::None => 0, Option::Some(v) => v });
    let b: Option<i64> = Option::None;
    println(match b { Option::None => 0, Option::Some(v) => v });
    let c = Option::Some(Color::Green);
    println(match c {
        Option::Some(Color::Red) => 1,
        Option::Some(Color::Green) => 2,
        Option::Some(Color::Blue) => 3,
        Option::None => 0
    });

    let r: Result<i64, String> = Result::Ok(5);
    println(match r { Result::Ok(v) => v, Result::Err(_) => -1 });
    let e: Result<i64, String> = Result::Err(string_from("bad"));
    println(match e { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    let unit_ok: Result<(), String> = Result::Ok(());
    println(match unit_ok { Result::Ok(()) => 1, Result::Err(_) => 0 });
    let unit_err: Result<(), String> = Result::Err(string_from("err"));
    println(match unit_err { Result::Ok(()) => 0, Result::Err(msg) => msg.len() as i64 });
    let opt_unit: Option<()> = Option::Some(());
    println(match opt_unit { Option::Some(()) => 7, Option::None => 0 });

    println(match add_one(5) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match add_one(-2) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    println(match ctor_ok(9) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match opt_double(3) { Option::Some(v) => v, Option::None => 0 });
    println(match opt_double(-3) { Option::Some(v) => v, Option::None => -1 });
    println(match ctor_none() { Option::Some(v) => v, Option::None => 0 });
    println(match unit_query(4) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match unit_query(-4) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    println(match propagate_cleanup(2) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match propagate_cleanup(-1) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });

    println(match mismatched_success_ok() { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match mismatched_success_opt(true) { Option::Some(v) => v, Option::None => -1 });
    println(match mismatched_success_opt(false) { Option::Some(v) => v, Option::None => -1 });
    println(match wrap_code(5) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match wrap_code(-3) { Result::Ok(v) => v, Result::Err(code) => code });
    println(match opt_unit_query(4) { Option::Some(v) => v, Option::None => 0 });
    println(match opt_unit_query(-4) { Option::Some(v) => v, Option::None => 0 });
    println(match conditional(5) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match conditional(1) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match conditional(-1) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    println(match explicit_result(8) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match explicit_option(8) { Option::Some(v) => v, Option::None => -1 });
    println(match loop_sum(5) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match loop_fail(2) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });

    let chk = Checked { base: 100 };
    println(match chk.run(5) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match chk.run(-5) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });

    let parse_closure = |x: i64| -> Result<i64, String> {
        let v = parse_pos(x)?;
        return Result::Ok(v * 3);
    };
    println(match parse_closure(4) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match parse_closure(-4) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });

    let t_ok = async_run(6);
    println(match t_ok.await { Result::Ok(v) => v, Result::Err(_) => -1 });
    let t_err = async_run(-6);
    println(match t_err.await { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });

    println(match outcomes::use_half(8) { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match outcomes::use_half(7) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    println(match outcomes::use_positive(5) { Option::Some(v) => v, Option::None => -1 });
    println(match outcomes::use_positive(-5) { Option::Some(v) => v, Option::None => 0 });

    let mut i: i64 = -4;
    while i < 4 {
        match option_owned(i) {
            Option::Some(s) => println(s.len() as i64),
            Option::None => println(0)
        }
        match propagate_cleanup(i) {
            Result::Ok(v) => println(v),
            Result::Err(msg) => println(msg.len() as i64)
        }
        i += 1;
    }
    println(match copy_option(true) { Option::Some(v) => v, Option::None => -1 });
    println(match copy_option(false) { Option::Some(v) => v, Option::None => 0 });
    println(match ctor_unit_mismatch() { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match ctor_option_unit_mismatch() { Option::Some(v) => v, Option::None => -1 });
    println(match ctor_ok_string_mismatch() { Result::Ok(v) => v, Result::Err(_) => -1 });
    println(match ctor_err_var(3) { Result::Ok(v) => v, Result::Err(msg) => msg.len() as i64 });
    println(match ctor_literal_ctx() { Option::Some(v) => v as i64, Option::None => -1 });
    0
}

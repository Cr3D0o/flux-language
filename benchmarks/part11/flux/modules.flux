mod math;
mod mixer;
mod engine;

fn main() -> i32 {
    let n: i64 = 24000000;
    println(engine::run(n));
    return 0;
}

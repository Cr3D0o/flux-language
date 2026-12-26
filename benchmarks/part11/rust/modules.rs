mod math;
mod mixer;
mod engine;

fn main() {
    let n: i64 = 24_000_000;
    println!("{}", engine::run(n));
}

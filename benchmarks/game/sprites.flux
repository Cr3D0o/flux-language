fn main() -> i32 {
    let n: usize = @N@;
    let frames: usize = @FRAMES@;
    let mut visible: i64 = 0;
    let mut total: i64 = 0;
    let mut f: usize = 0;
    while f < frames {
        let scroll: f32 = (f as f32) * 1.5f32;
        let mut j: usize = 0;
        while j < n {
            let x: f32 = ((j % 1024) as f32) * 0.75f32 + scroll;
            let y: f32 = ((j % 768) as f32) * 0.625f32;
            let sx: f32 = (x * 1.25f32 + 160.0f32) * 0.5f32;
            let sy: f32 = (y * 1.25f32 + 120.0f32) * 0.5f32;
            if sx >= 0.0f32 && sx < 640.0f32 && sy >= 0.0f32 && sy < 480.0f32 {
                visible += 1;
                total += ((sx + sy) * 16.0f32) as i64;
            }
            j += 1;
        }
        f += 1;
    }
    println(visible);
    println(total);
    return 0;
}

fn main() {
    let n: usize = @N@;
    let frames: usize = @FRAMES@;
    let mut visible: i64 = 0;
    let mut total: i64 = 0;
    for f in 0..frames {
        let scroll = (f as f32) * 1.5;
        for j in 0..n {
            let x = ((j % 1024) as f32) * 0.75 + scroll;
            let y = ((j % 768) as f32) * 0.625;
            let sx = (x * 1.25 + 160.0) * 0.5;
            let sy = (y * 1.25 + 120.0) * 0.5;
            if sx >= 0.0 && sx < 640.0 && sy >= 0.0 && sy < 480.0 {
                visible += 1;
                total += ((sx + sy) * 16.0) as i64;
            }
        }
    }
    println!("{}", visible);
    println!("{}", total);
}

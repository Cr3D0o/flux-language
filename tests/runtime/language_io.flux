struct Point { x: i64, y: i64 }
struct Empty {}
struct Profile { name: String, score: i32, active: bool }

enum Shape {
    Empty,
    Circle(i64),
    Rect { w: i64, h: i64 },
    Line(Point, Point),
    Note { text: String, weight: f64 },
}

enum Color { Red, Green, Blue }

fn main() -> i32 {
    let p = Point { x: 3, y: -4 };
    print(p);
    println("!");
    println(p);
    println(Point { x: 1, y: 2 });
    println(Empty {});

    let mut profile = Profile { name: string_from("Ada"), score: 7, active: true };
    println(profile);
    profile.score = 8;
    println(profile);

    println(Shape::Empty);
    println(Shape::Circle(5));
    println(Shape::Rect { w: 3, h: 4 });
    println(Shape::Line(Point { x: 1, y: 1 }, Point { x: 2, y: 2 }));
    println(Shape::Note { text: string_from("hi"), weight: 1.5 });
    let note = Shape::Note { text: string_from("keep"), weight: -2.0 };
    println(note);
    println(note);
    println(Color::Green);

    let name = string_from("FLUX");
    let msg = format("{}: {}+{}={}, {{x}}, {}", name, 2, 3, 5, true);
    println(msg);
    println(format("{} {} {} {} {}", 1i32, -2i64, 3u64, 2.5f32, 1.0 / 4.0));
    println(format("{}", p));
    println(format("{}", Shape::Rect { w: 1, h: 2 }));
    println(format("plain"));
    println(format("{{}}"));
    let dynamic = string_from("dyn: {} / {}");
    println(format(dynamic, "ok", 9));
    println(dynamic);
    println(format("").len());

    let all = args();
    println(all.len());
    println(all[0].len() > 0);
    println(all[1]);
    println(all[2]);
    println(all[3].len());
    println(format("[{}][{}]", all[1], all[2]));

    let dir = env_var("FLUX_TEST_DIR");
    let path = format("{}/sample.txt", dir);
    write_file(path, "hello file\nsecond\tline");
    let text = read_file(path);
    println(text);
    println(text.len());
    write_file(path, "overwritten");
    println(read_file(path));
    let empty_path = format("{}/empty.txt", dir);
    write_file(empty_path, "");
    let empty_text = read_file(empty_path);
    println(empty_text.len());
    let bin_path = format("{}/bin.dat", dir);
    write_file(bin_path, "a\0b");
    let bin = read_file(bin_path);
    println(bin.len());

    println(env_has("FLUX_TEST_GREETING"));
    println(env_var("FLUX_TEST_GREETING"));
    println(env_or("FLUX_TEST_GREETING", "unused"));
    println(env_or("FLUX_TEST_MISSING", "fallback"));
    println(env_has("FLUX_TEST_MISSING"));
    println(env_var("FLUX_TEST_MISSING").len());
    println(env_has("FLUX_TEST_EMPTY"));
    println(env_var("FLUX_TEST_EMPTY").len());
    println(set_env("FLUX_TEST_MADE", "created"));
    println(env_var("FLUX_TEST_MADE"));
    println(env_has("FLUX_TEST_MADE"));
    println(set_env("BAD=NAME", "x"));
    println(set_env("", "x"));

    println(parse_i64("42"));
    println(parse_i64("-9223372036854775808"));
    println(parse_i64("+00017"));
    println(parse_u64("18446744073709551615"));
    println(parse_u64("+0"));
    println(parse_f64("-2.5"));
    println(parse_f64("1.25e2"));
    println(parse_f64(".5") + parse_f64("1."));
    let num_text = format("{}", 123);
    println(parse_i64(num_text));
    println(num_text);

    0
}

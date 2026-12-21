fn main() -> i32 {
    let ch = channel_new(4);
    channel_send(ch, 7);
    channel_close(ch);
    println(channel_recv(ch));
    return 0;
}

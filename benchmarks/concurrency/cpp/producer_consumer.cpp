#include "common.hpp"

struct Queue {
    std::mutex mu;
    std::condition_variable not_empty;
    std::condition_variable not_full;
    std::vector<int64_t> buf;
    size_t cap;
    size_t head = 0;
    size_t tail = 0;
    size_t count = 0;

    explicit Queue(size_t cap_) : buf(cap_), cap(cap_) {}

    void send(int64_t value) {
        std::unique_lock<std::mutex> lock(mu);
        not_full.wait(lock, [&]() { return count != cap; });
        buf[tail] = value;
        tail = (tail + 1) % cap;
        count++;
        lock.unlock();
        not_empty.notify_one();
    }

    int64_t recv() {
        std::unique_lock<std::mutex> lock(mu);
        not_empty.wait(lock, [&]() { return count != 0; });
        int64_t value = buf[head];
        head = (head + 1) % cap;
        count--;
        lock.unlock();
        not_full.notify_one();
        return value;
    }
};

int main() {
    int64_t items = bench_small() ? 2000 : 100000;
    Queue q(256);
    int64_t sent_parts[2] = {};
    int64_t got_parts[2] = {};
    std::thread pt[2], ct[2];

    auto produce = [&](int id, int64_t base) {
        int64_t sum = 0;
        for (int64_t i = 0; i < items; i++) {
            int64_t value = base + i;
            q.send(value);
            sum += value;
        }
        sent_parts[id] = sum;
    };
    auto consume = [&](int id) {
        int64_t sum = 0;
        for (int64_t i = 0; i < items; i++) sum += q.recv();
        got_parts[id] = sum;
    };
    pt[0] = std::thread(produce, 0, 0);
    pt[1] = std::thread(produce, 1, 1000000);
    ct[0] = std::thread(consume, 0);
    ct[1] = std::thread(consume, 1);
    int64_t sent = 0, got = 0;
    for (int i = 0; i < 2; i++) {
        pt[i].join();
        ct[i].join();
        sent += sent_parts[i];
        got += got_parts[i];
    }
    std::printf("%lld\n%lld\n", (long long)sent, (long long)got);
    return 0;
}

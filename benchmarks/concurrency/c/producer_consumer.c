#include "common.h"

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t not_empty;
    pthread_cond_t not_full;
    int64_t *buf;
    size_t cap;
    size_t head;
    size_t tail;
    size_t count;
} Queue;

static void queue_init(Queue *q, size_t cap) {
    pthread_mutex_init(&q->mu, NULL);
    pthread_cond_init(&q->not_empty, NULL);
    pthread_cond_init(&q->not_full, NULL);
    q->buf = (int64_t *)malloc(cap * sizeof(int64_t));
    check_alloc(q->buf);
    q->cap = cap;
    q->head = 0;
    q->tail = 0;
    q->count = 0;
}

static void queue_destroy(Queue *q) {
    pthread_mutex_destroy(&q->mu);
    pthread_cond_destroy(&q->not_empty);
    pthread_cond_destroy(&q->not_full);
    free(q->buf);
}

static void queue_send(Queue *q, int64_t value) {
    pthread_mutex_lock(&q->mu);
    while (q->count == q->cap) pthread_cond_wait(&q->not_full, &q->mu);
    q->buf[q->tail] = value;
    q->tail = (q->tail + 1) % q->cap;
    q->count++;
    pthread_cond_signal(&q->not_empty);
    pthread_mutex_unlock(&q->mu);
}

static int64_t queue_recv(Queue *q) {
    pthread_mutex_lock(&q->mu);
    while (q->count == 0) pthread_cond_wait(&q->not_empty, &q->mu);
    int64_t value = q->buf[q->head];
    q->head = (q->head + 1) % q->cap;
    q->count--;
    pthread_cond_signal(&q->not_full);
    pthread_mutex_unlock(&q->mu);
    return value;
}

typedef struct {
    Queue *q;
    int64_t count;
    int64_t base;
    int64_t sum;
} Work;

static void *producer(void *p) {
    Work *w = (Work *)p;
    int64_t sum = 0;
    for (int64_t i = 0; i < w->count; i++) {
        int64_t value = w->base + i;
        queue_send(w->q, value);
        sum += value;
    }
    w->sum = sum;
    return NULL;
}

static void *consumer(void *p) {
    Work *w = (Work *)p;
    int64_t sum = 0;
    for (int64_t i = 0; i < w->count; i++) sum += queue_recv(w->q);
    w->sum = sum;
    return NULL;
}

int main(void) {
    int64_t items = bench_small() ? 2000 : 100000;
    Queue q;
    queue_init(&q, 256);
    Work producers[2] = { { &q, items, 0, 0 }, { &q, items, 1000000, 0 } };
    Work consumers[2] = { { &q, items, 0, 0 }, { &q, items, 0, 0 } };
    pthread_t pt[2], ct[2];
    for (int i = 0; i < 2; i++) {
        if (pthread_create(&pt[i], NULL, producer, &producers[i]) != 0) return 1;
        if (pthread_create(&ct[i], NULL, consumer, &consumers[i]) != 0) return 1;
    }
    int64_t sent = 0, got = 0;
    for (int i = 0; i < 2; i++) {
        pthread_join(pt[i], NULL);
        pthread_join(ct[i], NULL);
        sent += producers[i].sum;
        got += consumers[i].sum;
    }
    queue_destroy(&q);
    printf("%lld\n%lld\n", (long long)sent, (long long)got);
    return 0;
}

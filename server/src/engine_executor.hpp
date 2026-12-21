// Un único hilo es dueño del motor de GnuCash (no es thread-safe y usa estado
// global). Todo acceso a libgnucash pasa por EngineExecutor::run().
#pragma once

#include <condition_variable>
#include <deque>
#include <functional>
#include <future>
#include <mutex>
#include <thread>
#include <type_traits>

namespace gcapi {

class EngineExecutor {
public:
    EngineExecutor() : worker_([this] { loop(); }) {}

    ~EngineExecutor() {
        {
            std::lock_guard<std::mutex> lk(mu_);
            stopping_ = true;
        }
        cv_.notify_one();
        worker_.join();
    }

    EngineExecutor(const EngineExecutor&) = delete;
    EngineExecutor& operator=(const EngineExecutor&) = delete;

    // Ejecuta f en el hilo del motor y espera el resultado. Las excepciones
    // lanzadas por f se propagan al llamador.
    template <typename F>
    auto run(F&& f) -> std::invoke_result_t<F> {
        using R = std::invoke_result_t<F>;
        auto task = std::make_shared<std::packaged_task<R()>>(std::forward<F>(f));
        auto fut = task->get_future();
        {
            std::lock_guard<std::mutex> lk(mu_);
            queue_.emplace_back([task] { (*task)(); });
        }
        cv_.notify_one();
        return fut.get();
    }

private:
    void loop() {
        for (;;) {
            std::function<void()> job;
            {
                std::unique_lock<std::mutex> lk(mu_);
                cv_.wait(lk, [this] { return stopping_ || !queue_.empty(); });
                if (queue_.empty()) return;  // stopping_ y nada pendiente
                job = std::move(queue_.front());
                queue_.pop_front();
            }
            job();
        }
    }

    std::mutex mu_;
    std::condition_variable cv_;
    std::deque<std::function<void()>> queue_;
    bool stopping_ = false;
    std::thread worker_;  // último: se inicia cuando lo demás ya existe
};

}  // namespace gcapi

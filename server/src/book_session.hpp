// Ciclo de vida de la QofSession. Todos los métodos deben llamarse desde el
// hilo del EngineExecutor.
#pragma once

#include <gnc-engine.h>
#include <qofbook.h>
#include <qofsession.h>

#include <string>

namespace gcapi {

enum class SessionMode { Persistent, PerRequest };

struct BookConfig {
    std::string uri;
    SessionMode mode = SessionMode::Persistent;
    bool read_only = false;
    bool create_if_missing = false;
};

class BookSession {
public:
    explicit BookSession(BookConfig cfg) : cfg_(std::move(cfg)) {}
    ~BookSession() { close(); }

    BookSession(const BookSession&) = delete;
    BookSession& operator=(const BookSession&) = delete;

    // Ejecuta f(QofBook*) con el libro abierto. Si `write`, verifica errores
    // del backend y persiste (XML) al terminar. En modo per-request la sesión
    // se cierra siempre al final, también si f lanza.
    template <typename F>
    auto with_book(bool write, F&& f) {
        open(write);
        try {
            auto result = f(qof_session_get_book(session_));
            if (write) flush();
            if (cfg_.mode == SessionMode::PerRequest) close();
            return result;
        } catch (...) {
            if (cfg_.mode == SessionMode::PerRequest) close();
            throw;
        }
    }

    void open(bool for_write);
    void close();

    const BookConfig& config() const { return cfg_; }
    std::string public_uri() const;  // URI sin credenciales
    bool is_sql() const;

private:
    void begin(SessionOpenMode mode);
    void flush();
    void raise_if_error(const char* what);

    BookConfig cfg_;
    QofSession* session_ = nullptr;
    bool opened_read_only_ = false;
};

}  // namespace gcapi

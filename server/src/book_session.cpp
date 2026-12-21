#include "book_session.hpp"

#include "errors.hpp"

#include <Account.h>

#include <regex>

namespace gcapi {

namespace {

grpc::StatusCode code_for(QofBackendError err) {
    switch (err) {
        case ERR_BACKEND_LOCKED:
        case ERR_BACKEND_READONLY:
        case ERR_FILEIO_FILE_NOT_FOUND:
        case ERR_BACKEND_NO_SUCH_DB:
            return grpc::StatusCode::FAILED_PRECONDITION;
        default:
            return grpc::StatusCode::UNAVAILABLE;
    }
}

std::string describe(QofBackendError err, const char* msg) {
    std::string s = "backend error " + std::to_string(static_cast<int>(err));
    if (err == ERR_BACKEND_LOCKED)
        s += " (book is locked: is GnuCash or another server using it?)";
    if (msg && *msg) s += ": " + std::string(msg);
    return s;
}

}  // namespace

bool BookSession::is_sql() const {
    const auto& u = cfg_.uri;
    return u.rfind("sqlite3://", 0) == 0 || u.rfind("mysql://", 0) == 0 ||
           u.rfind("postgres://", 0) == 0;
}

std::string BookSession::public_uri() const {
    static const std::regex creds(R"(://[^/@]*@)");
    return std::regex_replace(cfg_.uri, creds, "://***@");
}

void BookSession::raise_if_error(const char* what) {
    QofBackendError err = qof_session_get_error(session_);
    if (err == ERR_BACKEND_NO_ERR) return;
    std::string msg = std::string(what) + ": " +
                      describe(err, qof_session_get_error_message(session_));
    qof_session_pop_error(session_);
    throw ApiError(code_for(err), msg);
}

void BookSession::begin(SessionOpenMode mode) {
    session_ = qof_session_new(qof_book_new());
    qof_session_begin(session_, cfg_.uri.c_str(), mode);
    QofBackendError err = qof_session_get_error(session_);
    if (err != ERR_BACKEND_NO_ERR) {
        std::string msg = describe(err, qof_session_get_error_message(session_));
        qof_session_destroy(session_);
        session_ = nullptr;
        throw ApiError(code_for(err), "cannot open book: " + msg);
    }
}

void BookSession::open(bool for_write) {
    if (for_write && cfg_.read_only)
        precondition("server was started with --read-only");

    // Ya abierto con permisos suficientes (modo persistente).
    if (session_ && (!for_write || !opened_read_only_)) return;
    close();

    // En per-request las lecturas no toman el lock, así funcionan aunque la
    // GUI tenga el libro abierto (pueden ver datos no guardados por la GUI).
    bool ro = cfg_.read_only ||
              (cfg_.mode == SessionMode::PerRequest && !for_write);
    try {
        begin(ro ? SESSION_READ_ONLY : SESSION_NORMAL_OPEN);
    } catch (const ApiError&) {
        if (!cfg_.create_if_missing || ro) throw;
        // ¿No existe? Crear el libro y guardarlo para materializar el store.
        // La sesión de creación se sigue usando (igual que los bindings de
        // Python): el libro ya está en memoria y cerrar/reabrir aquí pierde
        // el lock en el backend SQLite.
        begin(SESSION_NEW_STORE);
        // save() no hace nada si el libro está vacío (sin cuenta raíz) o
        // limpio. En ese caso el backend nunca se engancha al libro y los
        // commits posteriores se pierden en silencio. Por eso: crear la raíz,
        // marcar sucio y guardar, para que el backend cree las tablas.
        QofBook* book = qof_session_get_book(session_);
        gnc_book_get_root_account(book);
        qof_book_mark_session_dirty(book);
        qof_session_save(session_, nullptr);
        try {
            raise_if_error("creating new book");
        } catch (...) {
            close();
            throw;
        }
        opened_read_only_ = false;
        return;
    }
    qof_session_load(session_, nullptr);
    try {
        raise_if_error("loading book");
    } catch (...) {
        close();
        throw;
    }
    opened_read_only_ = ro;
}

void BookSession::flush() {
    raise_if_error("committing changes");
    // En SQL cada CommitEdit ya se escribió; en XML hay que guardar el archivo.
    if (!is_sql()) {
        qof_session_save(session_, nullptr);
        raise_if_error("saving book");
    }
}

void BookSession::close() {
    if (!session_) return;
    qof_session_end(session_);  // libera el lock
    qof_session_destroy(session_);
    session_ = nullptr;
}

}  // namespace gcapi

// gnucash-engine-server: expone libgnucash por gRPC.
//
//   gnucash-engine-server --book sqlite3:///data/book.gnucash \
//       [--listen 0.0.0.0:50051] [--session-mode persistent|per-request]
//       [--read-only] [--create-if-missing] [--account-separator :]
#include "book_session.hpp"
#include "engine_executor.hpp"
#include "errors.hpp"
#include "services.hpp"

#include <Account.h>
#include <gnc-engine.h>
#include <qoflog.h>

#include <grpcpp/ext/proto_server_reflection_plugin.h>
#include <grpcpp/grpcpp.h>

#include <csignal>
#include <cstring>
#include <iostream>
#include <thread>

namespace {

[[noreturn]] void usage(const char* msg) {
    std::cerr << "error: " << msg << "\n\n"
              << "usage: gnucash-engine-server --book URI [--listen ADDR]\n"
                 "         [--session-mode persistent|per-request]\n"
                 "         [--read-only] [--create-if-missing] [--account-separator SEP]\n";
    std::exit(2);
}

}  // namespace

int main(int argc, char** argv) {
    gcapi::BookConfig cfg;
    std::string listen = "0.0.0.0:50051";
    // Preferencia de la GUI (no vive en el libro); su valor por defecto es ":".
    std::string separator = ":";

    for (int i = 1; i < argc; ++i) {
        std::string a = argv[i];
        auto value = [&]() -> std::string {
            if (i + 1 >= argc) usage(("missing value for " + a).c_str());
            return argv[++i];
        };
        if (a == "--book") cfg.uri = value();
        else if (a == "--listen") listen = value();
        else if (a == "--session-mode") {
            std::string m = value();
            if (m == "persistent") cfg.mode = gcapi::SessionMode::Persistent;
            else if (m == "per-request") cfg.mode = gcapi::SessionMode::PerRequest;
            else usage("--session-mode must be persistent or per-request");
        } else if (a == "--read-only") cfg.read_only = true;
        else if (a == "--create-if-missing") cfg.create_if_missing = true;
        else if (a == "--account-separator") separator = value();
        else usage(("unknown argument " + a).c_str());
    }
    if (cfg.uri.empty()) usage("--book is required");

    // Bloquear señales antes de crear hilos; las atiende un hilo dedicado.
    sigset_t sigs;
    sigemptyset(&sigs);
    sigaddset(&sigs, SIGINT);
    sigaddset(&sigs, SIGTERM);
    pthread_sigmask(SIG_BLOCK, &sigs, nullptr);

    gcapi::EngineExecutor exec;
    gcapi::BookSession session(cfg);

    // Inicialización del motor en SU hilo (misma secuencia que los bindings
    // de Python, sin las partes de prefs/entorno que dependen de app-utils).
    try {
        exec.run([&] {
            qof_log_init();
            qof_init();
            char* no_args[1] = {nullptr};
            gnc_engine_init(0, no_args);
            gnc_set_account_separator(separator.c_str());
            // En modo persistente abrimos ya: falla rápido si el libro está
            // bloqueado y toma el lock durante toda la vida del proceso.
            if (cfg.mode == gcapi::SessionMode::Persistent) session.open(!cfg.read_only);
            return 0;
        });
    } catch (const gcapi::ApiError& e) {
        std::cerr << "fatal: " << e.what() << std::endl;
        return 1;
    }

    gcapi::Engine engine{exec, session};
    gcapi::BookServiceImpl book_svc(engine);
    gcapi::AccountServiceImpl account_svc(engine);
    gcapi::TransactionServiceImpl txn_svc(engine);
    gcapi::PriceServiceImpl price_svc(engine);

    grpc::reflection::InitProtoReflectionServerBuilderPlugin();
    grpc::ServerBuilder builder;
    builder.AddListeningPort(listen, grpc::InsecureServerCredentials());
    builder.RegisterService(&book_svc);
    builder.RegisterService(&account_svc);
    builder.RegisterService(&txn_svc);
    builder.RegisterService(&price_svc);
    std::unique_ptr<grpc::Server> server = builder.BuildAndStart();
    if (!server) {
        std::cerr << "fatal: cannot listen on " << listen << std::endl;
        return 1;
    }
    std::cerr << "gnucash-engine-server listening on " << listen << " book="
              << session.public_uri() << std::endl;

    std::thread signals([&] {
        int sig = 0;
        sigwait(&sigs, &sig);
        std::cerr << "signal " << sig << ", shutting down" << std::endl;
        server->Shutdown();
    });
    server->Wait();
    signals.join();

    // Cerrar la sesión en el hilo del motor libera el lock del libro.
    exec.run([&] {
        session.close();
        gnc_engine_shutdown();
        return 0;
    });
    return 0;
}

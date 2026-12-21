#pragma once

#include <grpcpp/grpcpp.h>

#include <stdexcept>
#include <string>

namespace gcapi {

// Error de dominio que se traduce 1:1 a un grpc::Status.
class ApiError : public std::runtime_error {
public:
    ApiError(grpc::StatusCode code, const std::string& msg)
        : std::runtime_error(msg), code_(code) {}
    grpc::StatusCode code() const { return code_; }
    grpc::Status status() const { return grpc::Status(code_, what()); }

private:
    grpc::StatusCode code_;
};

[[noreturn]] inline void invalid(const std::string& m) {
    throw ApiError(grpc::StatusCode::INVALID_ARGUMENT, m);
}
[[noreturn]] inline void not_found(const std::string& m) {
    throw ApiError(grpc::StatusCode::NOT_FOUND, m);
}
[[noreturn]] inline void precondition(const std::string& m) {
    throw ApiError(grpc::StatusCode::FAILED_PRECONDITION, m);
}
[[noreturn]] inline void internal(const std::string& m) {
    throw ApiError(grpc::StatusCode::INTERNAL, m);
}

}  // namespace gcapi

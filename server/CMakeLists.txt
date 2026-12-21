cmake_minimum_required(VERSION 3.16)
project(gnucash-engine-server CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

set(GNUCASH_PREFIX "/opt/gnucash" CACHE PATH "Prefijo de instalación de libgnucash")
set(PROTO_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../proto" CACHE PATH "Raíz de los .proto")

find_package(PkgConfig REQUIRED)
pkg_check_modules(GLIB REQUIRED IMPORTED_TARGET glib-2.0 gobject-2.0)
pkg_check_modules(GRPC REQUIRED IMPORTED_TARGET grpc++ protobuf)
find_program(PROTOC protoc REQUIRED)
find_program(GRPC_CPP_PLUGIN grpc_cpp_plugin REQUIRED)

# ---- generación de código desde el .proto
set(PROTO_FILE "${PROTO_DIR}/gnucash/v1/gnucash.proto")
set(GEN_DIR "${CMAKE_CURRENT_BINARY_DIR}/gen")
set(GEN_SRCS
    "${GEN_DIR}/gnucash/v1/gnucash.pb.cc"
    "${GEN_DIR}/gnucash/v1/gnucash.grpc.pb.cc")
add_custom_command(
    OUTPUT ${GEN_SRCS}
    COMMAND ${CMAKE_COMMAND} -E make_directory "${GEN_DIR}"
    COMMAND ${PROTOC} -I "${PROTO_DIR}"
            --cpp_out "${GEN_DIR}" --grpc_out "${GEN_DIR}"
            --plugin=protoc-gen-grpc=${GRPC_CPP_PLUGIN}
            "${PROTO_FILE}"
    DEPENDS "${PROTO_FILE}")

# ---- libgnucash
find_library(GNC_ENGINE gnc-engine PATHS "${GNUCASH_PREFIX}/lib" NO_DEFAULT_PATH REQUIRED)
find_library(GNC_CORE_UTILS gnc-core-utils PATHS "${GNUCASH_PREFIX}/lib" NO_DEFAULT_PATH REQUIRED)

add_executable(gnucash-engine-server
    src/main.cpp
    src/book_session.cpp
    src/convert.cpp
    src/services.cpp
    ${GEN_SRCS})
target_include_directories(gnucash-engine-server PRIVATE
    "${GEN_DIR}" "${GNUCASH_PREFIX}/include/gnucash")
target_link_libraries(gnucash-engine-server PRIVATE
    ${GNC_ENGINE} ${GNC_CORE_UTILS}
    PkgConfig::GLIB PkgConfig::GRPC grpc++_reflection)
set_target_properties(gnucash-engine-server PROPERTIES
    BUILD_RPATH "${GNUCASH_PREFIX}/lib;${GNUCASH_PREFIX}/lib/gnucash"
    INSTALL_RPATH "${GNUCASH_PREFIX}/lib;${GNUCASH_PREFIX}/lib/gnucash")

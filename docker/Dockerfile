# syntax=docker/dockerfile:1
# Construye libgnucash (sin GUI) y el gnucash-engine-server.
#   docker build -f docker/Dockerfile -t gnucash-engine-server .          (Rust)
#   docker build -f docker/Dockerfile --target runtime-cpp -t …-cpp .     (C++)

ARG UBUNTU=24.04
ARG GNUCASH_VERSION=5.14

# ------------------------------------------------------------------ libgnucash
FROM ubuntu:${UBUNTU} AS libgnucash
ARG GNUCASH_VERSION
ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential cmake ninja-build pkg-config git ca-certificates \
      libglib2.0-dev libxml2-dev libxslt1-dev xsltproc zlib1g-dev \
      gettext swig guile-3.0-dev libicu-dev \
      libboost-date-time-dev libboost-filesystem-dev libboost-locale-dev \
      libboost-program-options-dev libboost-regex-dev libboost-system-dev \
      libdbi-dev libdbd-sqlite3 libsqlite3-dev googletest \
    && rm -rf /var/lib/apt/lists/*

RUN git clone --depth 1 --branch ${GNUCASH_VERSION} \
      https://github.com/Gnucash/gnucash.git /src/gnucash

# WITH_GNUCASH=OFF compila solo libgnucash (engine + backends), sin GTK.
RUN DBD_DIR="/usr/lib/$(gcc -dumpmachine)/dbd" \
 && cmake -S /src/gnucash -B /build/gnucash -G Ninja \
      -DCMAKE_BUILD_TYPE=Release \
      -DCMAKE_INSTALL_PREFIX=/opt/gnucash \
      -DWITH_GNUCASH=OFF -DWITH_PYTHON=OFF \
      -DWITH_AQBANKING=OFF -DWITH_OFX=OFF \
      -DWITH_SQL=ON -DGNC_DBD_DIR="${DBD_DIR}" \
      -DCMAKE_C_FLAGS="-Wno-error" -DCMAKE_CXX_FLAGS="-Wno-error" \
 && cmake --build /build/gnucash \
 && cmake --install /build/gnucash \
 && rm -rf /build/gnucash

# ------------------------------------------------------------------ rust-dev
# Toolchain de Rust sobre libgnucash. Se usa para compilar y testear el
# workspace (ver scripts/cargo-docker.sh) y como base del build final.
FROM libgnucash AS rust-dev
RUN apt-get update && apt-get install -y --no-install-recommends \
      clang libclang-dev protobuf-compiler curl \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH \
    GNUCASH_PREFIX=/opt/gnucash \
    LD_LIBRARY_PATH=/opt/gnucash/lib:/opt/gnucash/lib/gnucash
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal \
      --default-toolchain stable --component clippy,rustfmt \
 && cargo install --locked cargo-nextest
WORKDIR /work

# ------------------------------------------------------------------ servidor (C++, se elimina al llegar a paridad)
FROM libgnucash AS server-build
RUN apt-get update && apt-get install -y --no-install-recommends \
      libgrpc++-dev libprotobuf-dev protobuf-compiler protobuf-compiler-grpc \
    && rm -rf /var/lib/apt/lists/*

COPY proto /src/app/proto
COPY server /src/app/server
RUN cmake -S /src/app/server -B /build/app -G Ninja \
      -DCMAKE_BUILD_TYPE=RelWithDebInfo \
      -DGNUCASH_PREFIX=/opt/gnucash \
      -DPROTO_DIR=/src/app/proto \
 && cmake --build /build/app \
 && install -m 0755 /build/app/gnucash-engine-server /usr/local/bin/

FROM server-build AS runtime-cpp
ENV LD_LIBRARY_PATH=/opt/gnucash/lib:/opt/gnucash/lib/gnucash
VOLUME /data
EXPOSE 50051
ENTRYPOINT ["gnucash-engine-server"]
CMD ["--listen", "0.0.0.0:50051", "--book", "sqlite3:///data/book.gnucash", "--session-mode", "persistent"]

# ------------------------------------------------------------------ servidor Rust
FROM rust-dev AS rust-build
COPY Cargo.toml Cargo.lock /work/
COPY crates /work/crates
COPY proto /work/proto
RUN --mount=type=cache,target=/opt/cargo/registry \
    --mount=type=cache,target=/work/target \
    cargo build --release --locked -p gnucash-server \
 && install -m 0755 target/release/gnucash-engine-server /usr/local/bin/

# Etapa final (por defecto). TODO: imagen mínima con solo las .so de runtime.
FROM libgnucash AS runtime
ENV LD_LIBRARY_PATH=/opt/gnucash/lib:/opt/gnucash/lib/gnucash
COPY --from=rust-build /usr/local/bin/gnucash-engine-server /usr/local/bin/
VOLUME /data
EXPOSE 50051
ENTRYPOINT ["gnucash-engine-server"]
CMD ["--listen", "0.0.0.0:50051", "--book", "sqlite3:///data/book.gnucash", "--session-mode", "persistent"]

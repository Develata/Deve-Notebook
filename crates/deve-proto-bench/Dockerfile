# Build context prepared by run-spike2-ledger.sh.
FROM rust:1.97.0-trixie AS source
ARG COMMIT
WORKDIR /src
COPY src/ /src/
RUN test "$(git rev-parse HEAD)" = "$COMMIT" \
 && test -z "$(git status --porcelain --untracked-files=all)"
COPY traces/ /traces/
RUN cd / && sha256sum -c /src/crates/deve-proto-bench/traces.sha256

FROM source AS diagnostic
COPY candidate.patch candidate.tar /candidate/
RUN if test -s /candidate/candidate.patch; then git apply /candidate/candidate.patch; fi \
 && tar -xf /candidate/candidate.tar \
 && DEVE_DIAGNOSTIC_SOURCE="$(sha256sum /candidate/candidate.patch /candidate/candidate.tar | sha256sum | cut -d' ' -f1)" \
    DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench --features metrics \
 && target/release/deve-proto-bench spike2-build-receipt --backend ledger --repo /src --out /build-receipt.json \
 && sha256sum /candidate/candidate.patch /candidate/candidate.tar target/release/deve-proto-bench > /diagnostic-build.sha256
ENTRYPOINT ["/src/target/release/deve-proto-bench"]

FROM source AS official
RUN test -z "$(git status --porcelain --untracked-files=all)" \
 && DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench --features metrics \
 && target/release/deve-proto-bench spike2-build-receipt --backend ledger --repo /src --out /build-receipt.json
ENTRYPOINT ["/src/target/release/deve-proto-bench"]

# run-p5-container.sh. The corpus is set up by the same `metrics` build as
# P2d's, kept apart: the `engine` build of that binary has the test kit in it.
FROM source AS p5
RUN export DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" \
 && cargo build --locked --release -p deve-proto-bench --features metrics \
 && cp target/release/deve-proto-bench /usr/local/bin/spike2 \
 && cargo build --locked --release -p deve-proto-bench --features engine --bin p5 \
 && cp target/release/p5 /usr/local/bin/p5 \
 && test -z "$(git status --porcelain --untracked-files=all)"
ENTRYPOINT ["p5"]

# run-wire-container.sh: the product host, the wire driver and the corpus's
# setup. Built one package at a time, so no feature of the bench reaches deve.
FROM source AS wire
RUN export DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" \
 && cargo build --locked --release -p deve-proto-bench --features metrics \
 && cp target/release/deve-proto-bench /usr/local/bin/spike2 \
 && cargo build --locked --release -p deve-proto-bench --features wire --bin wire \
 && cp target/release/wire /usr/local/bin/wire \
 && cargo build --locked --release -p deve --no-default-features --bin deve \
 && cp target/release/deve /usr/local/bin/deve \
 && cargo build --locked --release -p deve --features owner --example key_evidence \
 && cp target/release/examples/key_evidence /usr/local/bin/key_evidence \
 && test -z "$(git status --porcelain --untracked-files=all)"

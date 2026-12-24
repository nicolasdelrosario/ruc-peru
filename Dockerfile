FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY recursos recursos
COPY src src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
    && cp target/release/ruc-peru /ruc-peru \
    && mkdir /data

# Imagen estática: certificados raíz, un usuario sin privilegios y nada más.
FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /ruc-peru /ruc-peru
COPY --from=build --chown=nonroot:nonroot /data /data
ENV DATA_DIR=/data LISTEN_HOST=0.0.0.0
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=3s --retries=3 CMD ["/ruc-peru", "salud"]
ENTRYPOINT ["/ruc-peru"]
CMD ["servir"]

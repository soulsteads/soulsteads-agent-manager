# Test-only download helper for immutable, independently pinned CI fixtures.
download_verified() {
  local url="$1" destination="$2" digest="$3"
  # curl retries recognized transient HTTP/timeout failures only (plus
  # connection refusal). At most two retries, started within 30 seconds of
  # the first request; each transfer retains the original 180-second cap.
  # Do not use --retry-all-errors: permanent HTTP failures must refuse.
  curl -fsSL --proto '=https' --proto-redir '=https' --max-time 180 \
    --retry 2 --retry-delay 1 --retry-max-time 30 --retry-connrefused \
    "$url" -o "$destination" || return
  # Integrity failure is terminal, not a retryable transport error.
  printf '%s  %s\n' "$digest" "$destination" | sha256sum -c -
}

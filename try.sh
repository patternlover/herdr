#!/bin/sh
# Prova del fork (sidebar per cartella) senza toccare l'herdr installato:
# config e stato separati, si attacca al server gia' in esecuzione.
exec env -u HERDR_PANE_ID -u HERDR_SOCKET_PATH -u HERDR_ENV -u HERDR_BIN_PATH \
  HERDR_CONFIG_PATH="$HOME/.config/herdr-fork/config.toml" \
  XDG_STATE_HOME="$HOME/.local/state/herdr-fork" \
  "$HOME/dev/herdr-fork/target/release/herdr" "$@"

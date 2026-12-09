mpv_ipc "$ipc" '["set_property", "volume", 100]'
mpv_ipc "$ipc" '["add", "volume", 20]'
mpv_ipc "$ipc" '["set","volume","100"]'
mpv_ipc "$ipc" '["set_property", "ao-volume", 100]' || return 1

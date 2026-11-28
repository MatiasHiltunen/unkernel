# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 The Unkernel contributors

if [ -r /usr/lib/kw-distro ] && read -r _kw_distro < /usr/lib/kw-distro &&
	[ "$_kw_distro" = alpine ]; then
	case ":$PATH:" in
		*:/usr/lib/kw/android/bin:*) ;;
		*) export PATH="/usr/lib/kw/android/bin:$PATH" ;;
	esac
fi
unset _kw_distro

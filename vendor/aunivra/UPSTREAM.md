# Aunivra kernel snapshot

Source: https://github.com/itsskiwee/Aunivra

Base commit: `7e8c02239e2b1b8ba5dfb94415e1000ef126420e`

This directory contains the tiny i686 kernel, boot loader and application ABI.
Zìyóu changes extend the application address space, add VGA, mouse, clock,
network and entropy interfaces, expose task and free-page information, and
launch the desktop at boot.
The writable data volume also stores file mode bits and enforces owner access.
The original MIT and Apache-2.0 licenses are included here.

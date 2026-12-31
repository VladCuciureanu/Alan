# A friend's PC, for testing from outside

A new Windows 11 in a Hyper-V VM that reaches the internet only through a phone's hotspot. It shows what a friend sees while installing, and
whether connections from outside are direct.

Needs Windows with Hyper-V, a network cable, a free wireless card, 50 GB of disk and 6 GB of memory. All scripts except `disc.ps1` and `ask.ps1`
need admin rights.

1. Download the Windows 11 ISO from Microsoft and copy its SHA-256 from the same page.
2. `disc.ps1 -Installer <Alan's installer> -Out <disc.iso>` makes the disc with the answers for the setup. They accept Windows' license terms.
3. `create.ps1 -Windows <iso> -Sha256 <sum> -Disc <disc.iso> -Folder <new folder>` installs Windows. The user is `friend`, without a password.
4. Connect the PC's wireless card to the hotspot, then run `outside.ps1`. In the VM, run `ipconfig /renew`.
5. Install Alan from the VM's Downloads folder and join a room with an invite.
6. `remove.ps1` removes the VM. Remove the device from the room as well.

`helper.ps1` lets other programs use the VM through `ask.ps1` while its window is open. `install-helper.ps1`, run once, lets them open that window
themselves with `schtasks /run /tn "Alan VM helper"`; `install-helper.ps1 -Remove` takes that back.

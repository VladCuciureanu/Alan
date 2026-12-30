# Updates

How a new Alan gets to people who have one already, and what you do for it.

## What happens

1. Alan reads the version list at his start and once a day, or every hour while he cannot reach it.
2. If it names a newer version, he downloads that installer from beside the list, checks it, and shows "A new Alan is ready".
3. After a click on "Update", Windows asks once. Then the installed `Alan.exe` runs a second time with admin rights. It copies the installer to
   `C:\Program Files\Alan\update`, where only administrators can write, checks the copy, and starts it.
4. The installer shows only its progress, replaces the older version, and starts Alan again. Rooms, keys and settings are elsewhere and stay.

If anything fails, the Alan that is there goes on working and tries again later. A newer installer that somebody starts by hand also replaces the
older version without a question about uninstalling.

## What protects it

- The signature covers the installer's bytes, its file name and its version. So Alan refuses what is unsigned, changed, for another program or kind of PC,
  or not newer than himself. The list is not signed: whoever changes it can only hold an update back or offer another genuine, newer one.
- Everything is checked twice, the second time on the copy that runs. Swapping the downloaded file brings nothing.
- Only https, also after a redirect. At most 64 KB for the list and 100 MB for the installer.
- The window can ask whether there is a version, and for its installation. It cannot name an address or a file. The Windows service takes no part.

Whoever has the private key and its password can give every Alan a program that runs with admin rights. If it is stolen, the next version needs a new
public key. If it is lost, everybody has to install the next version by hand.

**Not Tauri's updater plugin:** it starts the installer from the user's temporary folder, where any program of the user can swap it after the check. It also
sets no limit on size and does not insist on https for the download. The keys and signatures are the ones of Tauri's own tool.

## Once: make the key

The commands on this page run in PowerShell, in the root of the repository. `C:\alan-update` stands for a folder that is in no repository. Choose a
new, long password first:

```powershell
New-Item -ItemType Directory C:\alan-update
Push-Location app
npx --no-install tauri signer generate --write-keys C:\alan-update\alan-update.key
Pop-Location
```

It asks for the password twice. Put `alan-update.key` and the password into a password manager. `alan-update.key.pub` is no secret.

## Each release

1. Raise `version` in `Cargo.toml`.
2. Write the list of licences anew with `node installer\third-party.mjs`, and commit `THIRD-PARTY.md` if it changed.
3. Build. The address is the one where the version list will be, and it cannot change later for those who have this Alan:

   ```powershell
   installer\build.ps1 -Wintun <path of wintun.dll> `
       -UpdateList https://github.com/<owner>/<repository>/releases/latest/download/updates.json `
       -UpdateKey C:\alan-update\alan-update.key.pub
   ```

   Without the last two, this Alan never looks for updates. With them, the build refuses a root certificate or the address of a front desk, because the
   installer is for everybody. `-NotPublic` allows it for an installer that only friends get.
4. Look for private things in the installer and the sources. The list with one value in each line stays outside of the repository:

   ```powershell
   installer\check-public.ps1 -Installer target\installer\Alan_<version>_x64-setup.exe -Private <list>
   ```
5. Sign it. This asks for the password and uploads nothing:

   ```powershell
   installer\release.ps1 -Installer target\installer\Alan_<version>_x64-setup.exe `
       -PrivateKey C:\alan-update\alan-update.key -UpdateKey C:\alan-update\alan-update.key.pub -Out C:\alan-update\<version>
   ```

   It refuses an installer that was built for another key or without updates, or changed since: whoever installed that would never get another version.
   It knows this from `Alan_<version>_x64-setup.exe.build.json`, which the build writes beside the installer. That file is not for uploading.
6. Try it in the VM, see below.
7. Make a release on GitHub that is not marked as a pre-release, and upload both files from that folder with their names unchanged. Publish it only when both
   are there.

The first Alan with these parameters has to be installed by hand. Older ones do not know about updates.

## Tests

`cargo test -p alan-app --features custom-protocol` tries wrong signatures, changed, older, replayed, large, cut and swapped files. `npm run test:window`
in `app` tries the texts. `test-release.ps1 -Installer <file>` tries the release tool with throwaway keys.

What only a real installation shows, in a VM ([outside](outside/README.md) makes one). This builds two versions, the present one and the next, with a key
that is deleted afterwards, and installs nothing:

```powershell
installer\trial\update.ps1 -Build @{ Wintun = '<path of wintun.dll>' }
```

Copy `target\update-trial\vm` into the VM. There, in that folder:

1. In a PowerShell with admin rights, and leave it open: `powershell -ExecutionPolicy Bypass -File serve.ps1 -Folder new`. Until it ends, the VM trusts a
   certificate that it made for `https://localhost`. It refuses to run on a real PC.
2. Install the version in `old`, join a room, choose another color, and start Alan again. "A new Alan is ready" appears.
3. Say no to Windows: nothing changes. Then yes: one question, a progress window, and Alan is back with the new version under "About Alan", the same
   room, name and color.
4. Again from the lower one, with `C:\Program Files\Alan\wintun.dll` held open by another program: the installer says that nothing was changed, and the
   older Alan comes back.
5. Again, but change one byte of the file in `%LOCALAPPDATA%\alan.app\update` before the click: Alan says that the update did not work, and downloads it again.
6. Again without internet at the start: no message, and everything works.
7. Install the lower one and start the higher installer by hand: no page about uninstalling, and the last page as usual.
8. The same as a user without admin rights, with the password of an administrator.
9. Double-click a file that ends in `.alan`: Alan opens. If another program had this ending before the installation, it still has it, and Alan is under "Open with".
10. Uninstall: `C:\Program Files\Alan` and the registry key `HKLM\Software\Classes\.alan` are gone.

## For developers

An error that means "this Alan is too old" becomes the same button through `updateOffer(code)` in `app/src/update.ts`. The head of the window uses it for the
code `update_needed`; a new place calls it with its code and shows the `text` and `button` that come back.

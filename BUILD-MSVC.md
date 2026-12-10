# Building the MSVC version

The cross-compiled exe that ships with this project is linked with the GNU
toolchain (mingw). Binaries built with the MSVC linker are flagged by heuristic
scanners considerably less often, with an otherwise identical program.

**Route A** does everything in the browser on github.com. Nothing is installed
on your machine, no commands are typed. This is the recommended route.

**Route B** builds locally on your Windows PC.

---

## Route A: entirely in the browser

### 1. Make sure the workflow file exists

Open your repository on github.com and look for the file
`.github/workflows/build.yml`.

If it is already there, skip to step 2.

If it is missing:

1. Click **Add file** at the top right of the file list, then **Create new
   file**.
2. Type this into the filename box, exactly as written including the slashes:
   `.github/workflows/build.yml` — GitHub turns each slash into a folder as you
   type.
3. Paste the contents of the workflow file into the editor.
4. Scroll down, leave *Commit directly to the main branch* selected, and click
   **Commit new file**.

### 2. Enable Actions if the repository is a fork

Click the **Actions** tab. On forked repositories GitHub disables workflows by
default and shows a yellow banner. Click **I understand my workflows, go ahead
and enable them**.

If you see a list of workflows instead, this step is already done.

### 3. Start the build

1. **Actions** tab.
2. In the left sidebar, click the workflow named **build**.
3. On the right, click the **Run workflow** dropdown.
4. Leave the branch as it is and click the green **Run workflow** button.

The page does not refresh by itself. Reload it after a few seconds and a new
run appears at the top with a yellow dot.

### 4. Collect the result

After roughly three to five minutes the dot turns into a green check mark.

1. Click the run.
2. Scroll to the bottom to the **Artifacts** box.
3. Click **micmute-windows-x64**. Your browser downloads a zip file.
4. Unpack it. It contains `micmute.exe` and a text file with the SHA256 sum.

Downloading artifacts requires being signed in to GitHub.

The run deliberately fails if the icon, manifest and version block could not be
embedded, so an exe without them never comes out of it. If the run shows a red
cross, open it and read the **Verify embedded resources** step.

### 5. Releases happen on their own

A release gives you a permanent download link and a version number others can
refer to. You do not create it by hand: every push to `main` — a direct commit
or a merged pull request — is built, and if the version in `Cargo.toml` has no
release yet, the run publishes one with the tag `v<version>`, the exe and its
checksum. Pushes that keep the version (README edits, for example) only build.

To ship a new version, raise it in all three places before or with the change:

| File | Where |
|---|---|
| `Cargo.toml` | `version = "3.0.2"` |
| `assets/micmute.rc` | `FILEVERSION` and `PRODUCTVERSION` (`3,0,2,0`), and the `FileVersion` and `ProductVersion` strings (`3.0.2.0`) — each appears twice |
| `assets/micmute.manifest` | `version="3.0.2.0"` |

If they disagree, the **Verify embedded resources** step stops the run before
anything is published. If program files changed but the version did not, the
run stays green and shows a yellow *No release* warning instead.

Pull requests are built too, so the check mark on the pull request tells you
whether the change compiles; the release only follows after the merge.

### Editing files in the browser

Whenever you want to change something in the repository, open the file, click
the pencil icon at the top right, edit, then scroll down and click **Commit
changes**. There is no need for a local checkout.

---

## Route B: locally on your Windows PC

### 1. Install the build tools

Rust needs the Microsoft linker and the Windows SDK for the MSVC target. Both
come with the Visual Studio Build Tools; Visual Studio itself is not required.

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools `
  --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Without winget: download the
[Build Tools for Visual Studio](https://visualstudio.microsoft.com/downloads/)
(under "Tools for Visual Studio"), select the **Desktop development with C++**
workload in the installer and leave the recommended components ticked. The
Windows SDK has to be included — that is where `rc.exe` for icon, manifest and
version block comes from.

Expect roughly 3–5 GB of disk space.

### 2. Install Rust

```powershell
winget install --id Rustlang.Rustup
```

Without winget: download `rustup-init.exe` from <https://rustup.rs> and run it.
The default choice (option 1) is correct and already selects the MSVC
toolchain.

Then open a **new** console so the changed PATH takes effect.

### 3. Check the toolchain

```powershell
rustc -vV
```

The output has to contain:

```
host: x86_64-pc-windows-msvc
```

If it says `x86_64-pc-windows-gnu`, switch with:

```powershell
rustup default stable-x86_64-pc-windows-msvc
```

### 4. Get the source and build

If you would rather not use git: on the repository page click the green
**Code** button, then **Download ZIP**, and unpack it. Otherwise:

```powershell
git clone https://github.com/<your-account>/<your-repo>.git
cd <your-repo>
cargo build --release
```

The first run compiles the `windows` crate and takes a few minutes, every
further run only seconds.

Result: `target\release\micmute.exe`

### 5. Check the result

```powershell
$info = (Get-Item target\release\micmute.exe).VersionInfo
$info.FileVersion
$info.ProductName
$info.FileDescription
(Get-FileHash target\release\micmute.exe -Algorithm SHA256).Hash
```

If the first three lines return values, the resources are embedded. The exe
then also shows an icon in Explorer.

If they stay empty, `build.rs` did not find the resource compiler — see
*Troubleshooting*.

---

## Troubleshooting

**`link.exe not found` or `MSVC not installed`**
The Build Tools are missing, or the "Desktop development with C++" workload was
not selected. Run the installer again and add it.

**Warning "Resources were NOT embedded"**
`build.rs` looks for `rc.exe` on PATH first and then under
`C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64\`. If it finds
nothing there, the Windows SDK is missing. As a workaround the build can be
started from the **x64 Native Tools Command Prompt for VS 2022** (Start menu,
*Visual Studio 2022* folder), which sets up PATH itself.

**`error: linker 'link.exe' not found` despite installing**
Close the console and open a new one. The installer only extends PATH for newly
started processes.

**The build works but the scanner still complains**
Then it is not the linker but the keyboard hook or the missing signature. The
*Antivirus* section in the README covers what is left: report the false
positive to Microsoft, or sign the binary.

**Route A: the run fails at "Verify embedded resources"**
The resource compiler was not found on the runner. Open the **Build** step and
look for a `cargo:warning` line, which names the reason.

---

## What the MSVC build does differently

Functionally nothing — same source, same behaviour, same configuration file.
Only the linker and the C runtime binding differ:

| | mingw (cross-compiled) | MSVC |
|---|---|---|
| Linker | `ld` from mingw-w64 | `link.exe` |
| C runtime | `msvcrt.dll` | Universal CRT |
| Heuristic false positives | more frequent | less frequent |
| Buildable on Linux | yes | no |

The two exe files therefore have different checksums. That is expected and not
a sign of a problem.

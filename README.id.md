# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Terjemahan ini membantu pembacaan; README berbahasa Inggris adalah versi acuan. Dokumentasi dan antarmuka mungkin masih berbahasa Inggris.

![Agent Manager — Lihat tempat agen Anda berjalan.](assets/masthead.svg)

[![Lisensi: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![Pemeriksaan GitHub Actions](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Rilis GitHub terbaru](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Status: rilis awal](https://img.shields.io/badge/status-early%20release-yellow)

**Kelola agen AI Anda dari satu tempat.**

Agent Manager menyediakan konsol web yang dihosting sendiri untuk tim Anda guna mengelola agen Hermes, OpenClaw, dan Soulsteads di berbagai mesin. Lihat tempat agen terdaftar berjalan, identifikasi sumber daya yang hilang, dan periksa agen mana yang berbagi layanan sebelum memulai ulang layanan tersebut. Setiap mesin menentukan apa yang dapat Anda lihat dan kendalikan, dan agen Anda tetap berjalan tanpa Manager.

**[Mulai](#quickstart) · [Sebelum memulai](#before-you-start) · [Lihat inventaris](#see-agent-manager-in-action) · [Semua panduan](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager saat digunakan

Buka **Overview** di Agent inventory untuk melihat mesin mana yang mengirim laporan dan apa yang memerlukan perhatian lebih lanjut. Dalam contoh ini, satu mesin tidak tersedia dan mesin lain melaporkan konfigurasi router yang hilang.

![Ikhtisar desktop Agent Manager menunjukkan dua dari tiga mesin mengirim laporan, dengan satu mesin yang tidak tersedia dan jalur Model Router yang hilang ditandai dalam inventaris.](assets/screenshots/agent-inventory-overview.webp)

*Tangkapan layar menampilkan data demo di Agent inventory.*

<a id="what-you-can-do"></a>
## Yang dapat Anda lakukan

- **Temukan dependensi sebuah agen.** Lihat mesin, layanan, dan sumber daya konfigurasi yang terdaftar secara bersamaan.
- **Rencanakan mulai ulang layanan.** Periksa agen yang berbagi gateway dan gunakan hanya kontrol yang boleh Anda operasikan.
- **Mulai dari skala kecil.** Daftarkan satu mesin dalam mode baca-saja, lalu tambahkan mesin lain atau kontrol yang diizinkan sesuai kebutuhan.

<a id="before-you-restart-a-shared-gateway"></a>
### Sebelum memulai ulang gateway bersama

Misalnya, agen dukungan Anda berhenti merespons. Buka agen tersebut di Manager untuk melihat mesin tempat gateway-nya berjalan dan agen terdaftar lain yang berbagi gateway itu. Jika Anda memiliki izin untuk memulai ulang layanan Linux tersebut, konfirmasikan dulu kepada orang-orang yang pekerjaannya mungkin terganggu, kemudian mulai ulang lewat konsol. Manager dapat memastikan layanan kembali berjalan; kirim pesan uji melalui aplikasi chat untuk memastikan agen benar-benar merespons.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Saat pengaturan agen tersebar di beberapa mesin

Jika agen catatan rilis Anda bekerja di mesin lab, tetapi chat dan papan tugasnya berjalan di tempat lain, buka entri inventarisnya untuk melihat semua komponen terdaftar tersebut sekaligus. Konfigurasi yang hilang atau mesin yang tidak dapat dijangkau menjadi titik awal pemeriksaan tanpa harus mencari ke setiap host. Anda dapat mulai dengan satu mesin dalam mode baca-saja, lalu menambahkan mesin lain ketika diperlukan.

<details>
<summary>Lihat sumber daya yang menjadi dependensi sebuah agen</summary>

Buka agen untuk melihat sumber daya terdaftar yang dikelompokkan berdasarkan mesin. Contoh ini menunjukkan chat, papan tugas, router, dan registri skill bersama yang dipakai agen catatan rilis. Hasil pengamatan ini bukan bukti bahwa aplikasi siap digunakan.

![Detail desktop agen catatan rilis mengelompokkan lima sumber daya terdaftar di studio dan lab serta menunjukkan bahwa field-kit tidak dapat melaporkan inventarisnya.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Sebelum memulai

- **Pilih alat yang tepat:** jika Anda hanya ingin mengobrol dengan satu agen pemrograman, mulailah dengan [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Tambahkan Manager ketika Anda perlu melihat dan mengelola agen terdaftar di berbagai mesin.
- **Inventaris awal kosong:** instalasi pertama membuat konsol lokal, bukan penemuan atau pendaftaran otomatis. Setelah masuk, [tambahkan profil pertama Anda](docs/service.md#add-your-first-profile).
- **Periksa platform:** Linux (glibc 2.39+, sesi pengguna systemd) atau macOS (sesi desktop), pada x86-64 dan ARM64; Bash, curl, dan OpenSSL. Tidak ada paket Windows yang diterbitkan.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Mulai cepat

**Bash** menginstal rilis stabil resmi terbaru setelah memverifikasi checksum yang diterbitkan dan memulai konsol web privat Anda. Jalankan sebagai pengguna Anda sendiri, bukan dengan `sudo`. [Periksa penginstal](install.sh) · [Persyaratan sistem](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Jalankan kembali perintah yang sama untuk memperbarui CLI di `~/.soulsteads/bin`. Konfigurasi yang sudah ada dipertahankan; layanan yang berhenti tidak dijalankan.

[v0.3.0](docs/service.md#create-your-first-owner): Build yang mendukung menyediakan penyiapan pemilik pertama dengan nama pengguna dan kata sandi; panduan menjelaskan jalur terminal privat untuk SSH.

Untuk memilih versi rilis yang tepat atau membangun main resmi, lihat [mode instalasi](docs/service.md#choose-what-to-install).

Buka alamat yang ditampilkan dengan browser pada mesin yang sama, kemudian ikuti petunjuk yang terlihat:

- **Access key:** gunakan kunci privat pada jalur yang ditampilkan penginstal. Jaga kerahasiaannya. Ini adalah petunjuk yang muncul pada instalasi baru rilis v0.2.0.
- **One-time enrollment code:** di host Manager, jalankan perintah yang ditampilkan penginstal. Masukkan kode ke browser, buat akun pemilik, dan masuk menggunakan nama pengguna serta kata sandi. Simpan kata sandi di pengelola kata sandi: pengaturan ulang dan rotasi kata sandi belum tersedia untuk metode masuk ini.
- **Private setup key:** jika instalasi lama menampilkan petunjuk ini, ikuti [panduan masuk pertama](docs/service.md#first-sign-in) untuk menyiapkan akun.

Lihat [masuk pertama dan akses jarak jauh](docs/service.md#first-sign-in) untuk informasi lebih lanjut.

**Konfirmasi keberhasilan pertama:** masuk, buka **Machines**, dan cari **local** beserta sumber daya **console**. Ini memastikan konsol berjalan, bukan memastikan bahwa agen telah terdaftar atau siap.

**Instal CLI saja** jika Anda belum ingin memulai layanan. Bash mengunduh rilis stabil resmi terbaru tanpa checkout repositori atau kompiler. Homebrew dapat menetapkan versi yang berbeda:

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Ikuti petunjuk PATH yang ditampilkan jika diperlukan. Atau, instal dengan Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Untuk menyiapkan layanan pengguna yang persisten, gunakan perintah Bash pertama di atas atau [mulai layanan yang diinstal melalui Homebrew](docs/service.md#homebrew-macos-and-linux). [Semua panduan](docs/guide.md).

*Bagian dari [infrastruktur tim agen Soulsteads](https://github.com/soulsteads/soulsteads). [Lihat daftar lengkap produk](https://github.com/soulsteads/soulsteads#what-you-can-do). Runtime agen dan layanan Anda yang sudah ada tetap terpisah.*

<a id="guides"></a>
## Panduan

- <a id="additional-machines"></a>[Hubungkan mesin lain melalui SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Pilih profil dan layanan yang dikelola](docs/operations.md#node-helper)
- [Amati dan kendalikan kontainer Docker yang terdaftar](docs/containers.md)
- [Kelola kredensial API dan SSH di Vault](docs/vault.md)
- [Lihat atau nonaktifkan plugin pada profil Hermes yang terdaftar](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Cadangkan skill Hermes yang ditemukan ke Skillstore privat](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Buka chat Agent Messaging dan aplikasi lain](docs/operations.md#connect-native-applications)
- [Impor profil Hermes atau cadangkan Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Jalankan pemeriksaan pengembangan](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->

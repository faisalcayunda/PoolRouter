---
title: Menyiapkan SSO (operator)
sidebar_position: 5
---

Halaman ini ringkasan untuk operator yang mengaktifkan SSO pada webserver PoolRouter. Langkah lengkap, contoh perintah, dan IdP tiruan untuk uji lokal ada di runbook deploy (bagian "SSO (OIDC)") dan di README backend. Bila dokumen itu berbeda dengan halaman ini, runbook yang berlaku.

SSO bersifat opsional dan hanya untuk login konsol admin. Autentikasi client downstream tidak berubah. Alurnya authorization code dengan PKCE (S256), `state`, dan `nonce`, dengan PoolRouter sebagai confidential client. Backend menukar kode, memverifikasi ID token, mengabaikan access token, lalu menerbitkan cookie sesinya sendiri.

## Urutan kerja

1. "Daftarkan client di IdP", per lingkungan: confidential client dengan grant `authorization_code`, redirect URI persis `<POOLROUTER_UI_ORIGIN>/admin/v1/auth/oidc/callback`, scope `openid`, dan metode autentikasi token yang cocok dengan `POOLROUTER_OIDC_AUTH_METHOD`.
2. "Isi variabel" di file env webserver (tabel di bawah).
3. "Buka egress" dari webserver ke host issuer, port 443. Hanya webserver yang membutuhkannya.
4. "Atur ingress" di depan nginx UI (lihat di bawah).
5. "Buat dan tautkan akun." Tidak ada pembuatan atau penautan otomatis. Lihat [Menautkan akun SSO](tautan-sso.md).

Start webserver dan `/readyz` tidak menghubungi IdP. IdP yang mati hanya membuat tombol "Masuk" di layar masuk SSO berujung ke `/login?sso=tidak_tersedia`. Selama itu, akun yang boleh memakai kata sandi masuk lewat `/login?metode=password` (lihat [Masuk ke konsol admin](konsol-masuk.md)).

## Variabel

`POOLROUTER_OIDC_ISSUER` kosong berarti SSO mati dan variabel `POOLROUTER_OIDC_*` lain diabaikan.

| Variabel | Catatan |
|---|---|
| `POOLROUTER_OIDC_ISSUER` | Wajib untuk mengaktifkan SSO. `https` wajib, kecuali `POOLROUTER_ENV` bernilai `dev` atau `ci`. Dibaca juga oleh `backend-cli`, hanya variabel ini. |
| `POOLROUTER_OIDC_CLIENT_ID` | Wajib bila issuer terisi. |
| `POOLROUTER_OIDC_AUTH_METHOD` | `client_secret_post` (bawaan), `client_secret_basic`, atau `private_key_jwt`. Sesuaikan dengan pendaftaran client di IdP. |
| `POOLROUTER_OIDC_CLIENT_SECRET` | Untuk dua metode pertama. Nilai langsung dulu, `POOLROUTER_OIDC_CLIENT_SECRET_FILE` sebagai cadangan. Mengisi keduanya ditolak. |
| `POOLROUTER_OIDC_CLIENT_KEY` | Untuk `private_key_jwt`: private key PEM, dengan aturan nilai dan `_FILE` yang sama. `POOLROUTER_OIDC_CLIENT_KEY_ID` opsional mengisi `kid`. |
| `POOLROUTER_OIDC_ID_TOKEN_ALGS` | Algoritma ID token, dipisah koma. Bawaan `RS256`, `ES256` boleh. |
| `POOLROUTER_OIDC_SUBJECT_CLAIM` | Klaim yang menjadi key akun, bawaan `sub`. |
| `POOLROUTER_OIDC_MFA_CLAIM` | Satu aturan `<klaim> contains <nilai>` atau `<klaim> equals <nilai>`, misalnya `amr contains otp`. Kosong berarti IdP tidak pernah dipercaya soal faktor kedua. |
| `POOLROUTER_OIDC_SCOPE`, `POOLROUTER_OIDC_CA_FILE` | Scope bawaan `openid`. Berkas CA tambahan untuk issuer dengan CA internal; Compose tidak memasangnya, pasang lewat file override. |

Secret klien dan private key ditolak oleh semua komponen selain webserver, termasuk `backend-cli`.

## Issuer harus persis

String issuer harus sama dengan `issuer` di dokumen discovery IdP, termasuk garis miring penutup. Klaim `iss` pada ID token dibandingkan apa adanya, byte demi byte. Salah satu karakter saja membuat semua login SSO gagal dengan `/login?sso=gagal`. Salin nilainya dari dokumen discovery, jangan menuliskannya dari ingatan.

## Klaim subjek harus immutable

`POOLROUTER_OIDC_SUBJECT_CLAIM` adalah key akun: siapa pun yang bisa mengubah nilainya di IdP bisa menjadi pemilik akun orang lain. Karena itu webserver menolak start bila diisi `email`, `preferred_username`, `name`, `nickname`, atau `phone_number` (tanpa membedakan huruf besar-kecil). Biarkan bawaan `sub` kecuali IdP Anda punya klaim lain yang terjamin tidak berubah.

## Ingress dan `set_real_ip_from`

Rate limiter pada `oidc/mulai` dan `oidc/callback` bekerja per alamat IP: 60 request per menit per IP. Rate limiter itu membaca `X-Real-IP`, yang diisi nginx UI dari `$remote_addr`. Bila ada ingress atau load balancer di depan nginx tanpa `set_real_ip_from`, semua request tampak berasal dari satu alamat, dan batas itu menjadi global: satu kantor yang login bersamaan bisa menghabiskannya untuk semua orang. Atur `set_real_ip_from` (dan `real_ip_header`) untuk alamat ingress di konfigurasi nginx. Ini relevan untuk PoC dan prod.

Nginx UI sengaja mematikan log akses untuk `/admin/v1/auth/oidc/callback`, karena `code` dan `state` ada di query string. Jangan menambahkan log yang memuat query path itu di lapisan lain (ingress, WAF).

## Mode kata sandi

Setelah SSO berjalan, atur siapa yang masih boleh memakai kata sandi lewat `POOLROUTER_ADMIN_LOGIN_PASSWORD` (`semua`, `platform_admin`, atau `mati`). Penjelasannya di [Masuk ke konsol admin](konsol-masuk.md). `mati` ditolak saat start bila issuer belum diatur.

## Yang belum terverifikasi

Perilaku IdP produksi belum diuji terhadap dokumen discovery aslinya: metode autentikasi token bawaan, nilai `acr` dan `amr`, `end_session_endpoint`, algoritma, rantai sertifikat issuer, dan apakah cookie sesi `SameSite=Strict` terkirim pada request pertama setelah callback lintas situs. Uji satu kali di setiap lingkungan sebelum mengandalkannya.

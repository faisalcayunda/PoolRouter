# Autentikasi: login, langkah MFA, step-up

MFA TOTP bersifat opsional untuk setiap peran (ADR-0011): tidak ada kewajiban, tidak ada pendaftaran
sebelum sesi, dan tidak ada kode dari admin lain. Pendaftaran, penggantian kode pemulihan dan
penonaktifan dilakukan pemiliknya sendiri di `/keamanan` (`features/keamanan/`).

## Login

| Layar / alur                | Respons API yang memicunya                | Catatan                                                                                                                                                                                                                                                                                                                                      |
| --------------------------- | ----------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `LoginScreen` (S01)         | `GET /auth/metode`                        | Satu cara masuk per halaman. `sso` false: hanya form kata sandi. `sso` true: satu aksi utama "Masuk" (`<a>` ke `/admin/v1/auth/oidc/mulai?kembali=`) menggantikan form, tanpa pemisah. `?metode=password` membuka form darurat bila `password` bukan `mati`. `password` = `mati` tanpa SSO: pemberitahuan; `platform_admin` memberi catatan. |
| `MfaFlow` + `MfaCodeScreen` | `POST /auth/login` 200 `{langkah: "mfa"}` | Kode TOTP (6 digit) atau kode pemulihan; `POST /auth/mfa`. Login pemulihan memasang banner info.                                                                                                                                                                                                                                             |

Bingkai ketiga layar (`AuthShell.tsx`) dan motif jalurnya dijelaskan di DESIGN.md, bagian Brand surface
(sign-in). Motifnya SVG inline; tidak ada aset gambar login.

Callback SSO selalu mengalihkan ke UI. `/login?sso=<kode>` menampilkan pesan per kode
(`tidak_tersedia`, `ditolak_idp`, `akun_tidak_terdaftar`, `kedaluwarsa`, `gagal`; kode lain dibaca `gagal`) lalu
membuang query dengan `replaceState`. `/login?langkah=mfa` langsung membuka layar kode MFA (cookie pra-sesi sudah
terpasang). Mode tautkan kembali ke `/keamanan?sso=<kode>` (lihat `features/keamanan/SsoCard.tsx`): kartu SSO
hanya tampil bila `metode.sso` true; tautkan dan lepas meminta kata sandi di dialog.

`/login` memanggil `GET /auth/sesi` lebih dulu (`LoginRoute` di `app/AppRoot.tsx`): sesi hidup berarti
`replaceState('/')` tanpa menampilkan form; 401 atau galat lain menampilkan form.

## Step-up (`useMfaSegar`)

Operasi sensitif dijawab 403 `mfa_diperlukan` bagi pengguna ber-TOTP yang belum memverifikasi kode
dalam 15 menit. `useMfaSegar(client)` membungkus operasi itu (daftar `OPERASI_MFA_SEGAR`, yang memuat `createArsipRestore` tetapi sengaja tidak `listArsipRestore` dan `listProvidersAuditor`, keduanya hanya membaca): 403 membuka
dialog kode, `POST /auth/me/mfa/verifikasi`, lalu permintaan diulang SATU kali. Galat kedua sampai ke
layar apa adanya; membatalkan dialog melempar 403 aslinya. Layar merender `dialogMfa` sekali.
`ClientAddDialog` memakainya untuk `putWebhookConfig` (alamat webhook client baru). `SsoKonfirmasiDialog` memakainya untuk `tautkanSso`: kata sandi yang sama dikirim ulang setelah kode diverifikasi.

## Data sensitif (AC-31)

`otpauth_uri`, kunci setup dan kode pemulihan hanya hidup di state komponen pemanggil: bukan cache
Query, bukan storage atau URL, dan tidak pernah masuk `aria-label`, Snackbar atau pesan galat.

## Banner kode pemulihan

`RecoveryBanner` memakai `Me.mfa.aktif` dan `sisa_kode_pemulihan`; "Buat kode baru" menautkan ke
`/keamanan`. Setelah perubahan MFA, layar Keamanan mengirim `ME_BERUBAH_EVENT` dan `useSesi` membaca
ulang `GET /auth/me` tanpa memunculkan pemuat.

import createClient from 'openapi-fetch';
import type { components, paths } from './schema.gen';

export type Schemas = components['schemas'];
export type LogCariRequest = Schemas['LogCariRequest'];
export type LogPage = Schemas['LogPage'];
export type LogBaris = Schemas['LogBaris'];
export type KuotaTracker = Schemas['KuotaTracker'];
export type NikCariRequest = Schemas['NikCariRequest'];
export type PayloadOpenRequest = Schemas['PayloadOpenRequest'];
export type PayloadView = Schemas['PayloadView'];
export type EksporRequest = Schemas['EksporRequest'];
export type AuditCariRequest = Schemas['AuditCariRequest'];
export type AuditAksesPage = Schemas['AuditAksesPage'];
export type AuditAksesBaris = Schemas['AuditAksesBaris'];
export type UpstreamPool = Schemas['UpstreamPool'];
export type UpstreamPoolConfig = Schemas['UpstreamPoolConfig'];
export type DownstreamPool = Schemas['DownstreamPool'];
export type DownstreamPoolConfig = Schemas['DownstreamPoolConfig'];
export type Rute = Schemas['Rute'];
export type RuteConfig = Schemas['RuteConfig'];
export type StrategiRute = Schemas['StrategiRute'];
export type KeadaanAkunUpstream = Schemas['KeadaanAkunUpstream'];
export type KesehatanUpstreamPool = Schemas['KesehatanUpstreamPool'];
export type UpstreamPoolSecret = Schemas['UpstreamPoolSecret'];
export type UpstreamPoolSecretDaftar = Schemas['UpstreamPoolSecretDaftar'];
export type PratinjauK20 = Schemas['PratinjauK20'];
export type HasilK20 = Schemas['HasilK20'];
export type ValidasiErrorAdmin = Schemas['ValidasiErrorAdmin'];
export type LoginRequest = Schemas['LoginRequest'];
export type Me = Schemas['Me'];
export type PreferensiUpdate = Schemas['PreferensiUpdate'];
export type KodeMfaRequest = Schemas['KodeMfaRequest'];
export type MfaMulaiRequest = Schemas['MfaMulaiRequest'];
export type MfaNonaktifRequest = Schemas['MfaNonaktifRequest'];
export type MfaKodePemulihanRequest = Schemas['MfaKodePemulihanRequest'];
export type MetodeAuth = Schemas['MetodeAuth'];
export type SsoMandiriRequest = Schemas['SsoMandiriRequest'];
export type SsoTautkanUrl = Schemas['SsoTautkanUrl'];
export type KonfirmasiMfaRequest = Schemas['KonfirmasiMfaRequest'];
export type MfaDaftar = Schemas['MfaDaftar'];
export type MfaKonfirmasi = Schemas['MfaKonfirmasi'];
export type SesiStatus = Schemas['SesiStatus'];
export type Provider = Schemas['Provider'];
export type ProviderConfig = Schemas['ProviderConfig'];
export type SecretRingkas = Schemas['SecretRingkas'];
export type Endpoint = Schemas['Endpoint'];
export type EndpointConfig = Schemas['EndpointConfig'];
export type Client = Schemas['Client'];
export type ClientConfig = Schemas['ClientConfig'];
export type ClientEndpoints = Schemas['ClientEndpoints'];
export type Credential = Schemas['Credential'];
export type CredentialCreate = Schemas['CredentialCreate'];
export type CredentialSecret = Schemas['CredentialSecret'];
export type WebhookConfig = Schemas['WebhookConfig'];
export type WebhookConfigPut = Schemas['WebhookConfigPut'];
export type WebhookLog = Schemas['WebhookLog'];
export type WebhookSecret = Schemas['WebhookSecret'];
export type AllowlistEntry = Schemas['AllowlistEntry'];
export type AllowlistPut = Schemas['AllowlistPut'];
export type Dashboard = Schemas['Dashboard'];
export type DashboardUpstreamPool = Schemas['DashboardUpstreamPool'];
export type DashboardTitikWaktu = Schemas['DashboardTitikWaktu'];
export type DashboardRincianMasalah = Schemas['DashboardRincianMasalah'];
export type DashboardMasalahItem = Schemas['DashboardMasalahItem'];
export type RentangDashboard = Schemas['RentangDashboard'];
export interface DashboardQueryParams {
  rentang?: RentangDashboard;
  client_id?: string;
  upstream_pool_id?: string;
  endpoint_id?: string;
}
export type AmbangAlert = Schemas['AmbangAlert'];
export type AmbangAlertNama = Schemas['AmbangAlertNama'];
export type AmbangAlertPut = Schemas['AmbangAlertPut'];
export type PenggunaAdmin = Schemas['PenggunaAdmin'];
export type PenggunaBuatRequest = Schemas['PenggunaBuatRequest'];
export type PenggunaBuatHasil = Schemas['PenggunaBuatHasil'];
export type PenggunaBeriPeranRequest = Schemas['PenggunaBeriPeranRequest'];
export type PasswordSementara = Schemas['PasswordSementara'];
export type GantiPasswordRequest = Schemas['GantiPasswordRequest'];
export type Peran = Schemas['Peran'];
export type ArsipRestoreRequest = Schemas['ArsipRestoreRequest'];
export type ArsipRestoreDiterima = Schemas['ArsipRestoreDiterima'];
export type ArsipRestoreItem = Schemas['ArsipRestoreItem'];
export type ArsipRestorePage = Schemas['ArsipRestorePage'];
export type StatusRestore = Schemas['StatusRestore'];
export type ProviderAuditor = Schemas['ProviderAuditor'];
export type ProviderAuditorPage = Schemas['ProviderAuditorPage'];

const ADMIN_PREFIX = '/admin/v1';

/**
 * Problem detail (RFC 9457) the admin API returns on 4xx; the UI maps `code` (and `errors[].type`)
 * to catalog copy. There is no `type` member: its absence means `about:blank`.
 */
export interface Problem {
  title?: string;
  status?: number;
  code?: string;
  detail?: string | null;
  errors?: ValidasiErrorAdmin[];
}

export interface EksporBerkas {
  blob: Blob;
  filename: string;
  /** `Repr-Digest` sha-256, when the server sent one. */
  digest: string | null;
}

export class ApiError extends Error {
  readonly status: number;
  readonly problem: Problem | null;
  /** Seconds from the `Retry-After` header, when the server sent one (ADR-0003 3.6 throttle). */
  readonly retryAfterDetik: number | null;

  constructor(status: number, problem: Problem | null, retryAfterDetik: number | null = null) {
    super(problem?.code ?? problem?.title ?? `HTTP ${status}`);
    this.name = 'ApiError';
    this.status = status;
    this.problem = problem;
    this.retryAfterDetik = retryAfterDetik;
  }

  /** Stable code from the problem body, or a synthetic `http_<status>` when the body had none. */
  get code(): string {
    return this.problem?.code ?? `http_${this.status}`;
  }
}

/**
 * The API client is a typed `openapi-fetch` client over `schema.gen.ts` (ADR-0003 4). Tests pass a
 * fetch stub and the app can swap the API origin via `VITE_ADMIN_API_B`.
 */
export type Fetch = (input: Request) => Promise<Response>;

export interface ApiClientOptions {
  /** Origin only (`https://host`); the `/admin/v1` prefix lives in the operation paths. */
  origin?: string;
  fetch?: Fetch;
}

export interface RequestOptions {
  signal?: AbortSignal;
  /** Auditor reason (ADR-0004): travels in `X-Alasan`, never in the URL. */
  alasan?: string;
}

/**
 * Langkah lanjutan setelah kata sandi benar untuk akun ber-TOTP (AC-9, ADR-0011). Server menjawab
 * 200 `{langkah: "mfa"}` dengan cookie pra-sesi `__Host-pr_mfa`; akun tanpa TOTP mendapat 204.
 */
export type LangkahLogin = Schemas['Langkah'];

export interface ApiClient {
  /**
   * POST /auth/login — 204 menerbitkan cookie `__Host-pr_session` (hasil null); 200 `{langkah}`
   * berarti masih perlu langkah MFA.
   */
  login(body: LoginRequest, options?: RequestOptions): Promise<LangkahLogin | null | void>;
  /** POST /auth/mfa — langkah kedua login: kode TOTP atau kode pemulihan; 204 menerbitkan sesi. */
  verifikasiMfa(body: KodeMfaRequest, options?: RequestOptions): Promise<void>;
  /** GET /auth/metode (publik) — metode login yang boleh ditawarkan layar masuk. */
  getMetodeAuth(options?: RequestOptions): Promise<MetodeAuth>;
  /** POST /auth/me/mfa/daftar — kata sandi diketik ulang; URI otpauth ditampilkan sekali. */
  mulaiDaftarMfaMandiri(body: MfaMulaiRequest, options?: RequestOptions): Promise<MfaDaftar>;
  /** POST /auth/me/mfa/daftar/konfirmasi — kode TOTP pertama; mengembalikan 10 kode pemulihan sekali. */
  konfirmasiDaftarMfaMandiri(
    body: KonfirmasiMfaRequest,
    options?: RequestOptions,
  ): Promise<MfaKonfirmasi>;
  /** POST /auth/me/mfa/nonaktifkan — kata sandi plus tepat satu kode (TOTP atau pemulihan). */
  nonaktifkanMfaMandiri(body: MfaNonaktifRequest, options?: RequestOptions): Promise<void>;
  /** POST /auth/me/sso/tautkan — kata sandi diketik ulang; mengembalikan URL IdP untuk `location.assign`. */
  tautkanSso(body: SsoMandiriRequest, options?: RequestOptions): Promise<SsoTautkanUrl>;
  /** POST /auth/me/sso/lepas — kata sandi diketik ulang; 204. 409 `kata_sandi_dimatikan` bila akun akan terkunci. */
  lepasSso(body: SsoMandiriRequest, options?: RequestOptions): Promise<void>;
  /** POST /auth/me/mfa/kode-pemulihan — kata sandi plus kode TOTP; kode lama tidak berlaku. */
  gantiKodePemulihan(
    body: MfaKodePemulihanRequest,
    options?: RequestOptions,
  ): Promise<MfaKonfirmasi>;
  /** POST /auth/me/mfa/verifikasi — step-up: sesi dianggap segar 15 menit untuk operasi sensitif. */
  verifikasiMfaSesi(body: KodeMfaRequest, options?: RequestOptions): Promise<void>;
  /** POST /auth/logout — clears the session cookie. */
  logout(options?: RequestOptions): Promise<void>;
  /** GET /auth/me — current identity (role drives the shell). */
  me(options?: RequestOptions): Promise<Me>;
  /** PATCH /auth/me/preferensi — simpan bahasa UI pengguna sendiri. */
  updatePreferensi(body: PreferensiUpdate, options?: RequestOptions): Promise<PreferensiUpdate>;
  /** GET /auth/sesi — idle and absolute deadlines for the shell warnings. */
  getSesi(options?: RequestOptions): Promise<SesiStatus>;
  /** POST /auth/sesi/perpanjang — resets the idle timer only. */
  perpanjangSesi(options?: RequestOptions): Promise<SesiStatus>;
  /** POST /log/cari — POST so filters never reach the access log (section 18.3). */
  cariLog(body: LogCariRequest, options?: RequestOptions): Promise<LogPage>;
  /** POST /log/ekspor — operational CSV export (operator & auditor), masked NIK. */
  eksporLogOperasional(
    body: LogCariRequest,
    options?: RequestOptions,
  ): Promise<{ blob: Blob; filename: string }>;
  /** POST /auditor/log/cari-nik — auditor only, exact 16-digit NIK. */
  cariLogNik(body: NikCariRequest, options?: RequestOptions): Promise<LogPage>;
  /** POST /auditor/arsip/restore: auditor, MFA segar; 202 `{restore_id, status: antre}`. NIK optional, never stored in clear. */
  createArsipRestore(
    body: ArsipRestoreRequest,
    options?: RequestOptions,
  ): Promise<ArsipRestoreDiterima>;
  /** GET /auditor/arsip/restore: the caller's own restore requests, newest first (no step-up: it only reads). */
  listArsipRestore(
    params?: { status?: StatusRestore; kursor?: string },
    options?: RequestOptions,
  ): Promise<ArsipRestorePage>;
  /** GET /auditor/providers: every provider's id and name, for the archive form (auditor only, no step-up). */
  listProvidersAuditor(options?: RequestOptions): Promise<ProviderAuditorPage>;
  /** POST /auditor/payload — one `lihat_payload` audit row per opening. */
  bukaPayload(body: PayloadOpenRequest, options?: RequestOptions): Promise<PayloadView>;
  /** POST /auditor/log/ekspor — CSV; above 10,000 rows a 422 arrives instead of a file. */
  eksporLog(body: EksporRequest, options?: RequestOptions): Promise<EksporBerkas>;
  /** POST /auditor/audit-akses/cari — auditor only, range max 31 days. */
  cariAuditAkses(body: AuditCariRequest, options?: RequestOptions): Promise<AuditAksesPage>;
  /** GET /kuota — read-only quota tracker rows from the DB (US-12, KP-07). */
  kuota(upstreamPoolId?: string, options?: RequestOptions): Promise<KuotaTracker[]>;
  /** GET /upstream-pools — read-only lookup for the quota tracker filter. */
  upstreamPools(options?: RequestOptions): Promise<UpstreamPool[]>;
  /** GET /upstream-pools/{id} — detail for the edit form. */
  getUpstreamPool(id: string, options?: RequestOptions): Promise<UpstreamPool>;
  /** POST /upstream-pools — platform admin only. */
  createUpstreamPool(body: UpstreamPoolConfig, options?: RequestOptions): Promise<UpstreamPool>;
  /** PUT /upstream-pools/{id} — full replacement; `alasan` required. */
  updateUpstreamPool(
    id: string,
    body: UpstreamPoolConfig,
    options?: RequestOptions,
  ): Promise<UpstreamPool>;
  /** POST /upstream-pools/{id}/aktifkan. */
  aktifkanUpstreamPool(id: string, options?: RequestOptions): Promise<UpstreamPool>;
  /** POST /providers/{id}/aktifkan; tanpa dialog K-20 (ADR-0001 3a.1). */
  aktifkanProvider(id: string, options?: RequestOptions): Promise<Provider>;
  /** GET /providers/{id}/pratinjau-nonaktif (K-20). */
  pratinjauNonaktifProvider(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /providers/{id}/nonaktifkan (K-20). */
  nonaktifkanProvider(id: string, alasan: string, options?: RequestOptions): Promise<HasilK20>;
  /** GET /upstream-pools/{id}/kesehatan: keadaan akun di Redis (ADR-0014 D3); 503 bila Redis mati. */
  getUpstreamPoolKesehatan(id: string, options?: RequestOptions): Promise<KesehatanUpstreamPool>;
  /** GET /upstream-pools/{id}/secrets: nama dan versi override akun, tanpa nilai. */
  listUpstreamPoolSecrets(id: string, options?: RequestOptions): Promise<UpstreamPoolSecretDaftar>;
  /** PUT /upstream-pools/{id}/secrets/{nama}: nilai write-only; step-up MFA. */
  putUpstreamPoolSecret(
    id: string,
    nama: string,
    nilai: string,
    options?: RequestOptions,
  ): Promise<void>;
  /** DELETE /upstream-pools/{id}/secrets/{nama}: akun kembali ke nilai global; step-up MFA. */
  deleteUpstreamPoolSecret(id: string, nama: string, options?: RequestOptions): Promise<void>;
  /** GET /upstream-pools/{id}/pratinjau-nonaktif (K-20). */
  pratinjauNonaktifUpstreamPool(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /upstream-pools/{id}/nonaktifkan (K-20). */
  nonaktifkanUpstreamPool(id: string, alasan: string, options?: RequestOptions): Promise<HasilK20>;
  /** GET /downstream-pools. */
  listDownstreamPools(options?: RequestOptions): Promise<DownstreamPool[]>;
  /** GET /downstream-pools/{id}. */
  getDownstreamPool(id: string, options?: RequestOptions): Promise<DownstreamPool>;
  /** POST /downstream-pools. */
  createDownstreamPool(
    body: DownstreamPoolConfig,
    options?: RequestOptions,
  ): Promise<DownstreamPool>;
  /** PUT /downstream-pools/{id} — `alasan` required. */
  updateDownstreamPool(
    id: string,
    body: DownstreamPoolConfig,
    options?: RequestOptions,
  ): Promise<DownstreamPool>;
  /** POST /downstream-pools/{id}/aktifkan. */
  aktifkanDownstreamPool(id: string, options?: RequestOptions): Promise<DownstreamPool>;
  /** GET /downstream-pools/{id}/pratinjau-nonaktif (K-20). */
  pratinjauNonaktifDownstreamPool(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /downstream-pools/{id}/nonaktifkan (K-20). */
  nonaktifkanDownstreamPool(
    id: string,
    alasan: string,
    options?: RequestOptions,
  ): Promise<HasilK20>;
  /** GET /providers — platform admin only. */
  listProviders(options?: RequestOptions): Promise<Provider[]>;
  /** GET /providers/{id} — provider detail for the edit form. */
  getProvider(id: string, options?: RequestOptions): Promise<Provider>;
  /** POST /providers — create; old versions stay intact on update. */
  createProvider(body: ProviderConfig, options?: RequestOptions): Promise<Provider>;
  /** PUT /providers/{id} — update; old versions stay intact (V-03). */
  updateProvider(id: string, body: ProviderConfig, options?: RequestOptions): Promise<Provider>;
  /** GET /endpoints — platform admin only. */
  listEndpoints(options?: RequestOptions): Promise<Endpoint[]>;
  /** GET /endpoints/{id} — detail untuk form sunting. */
  getEndpoint(id: string, options?: RequestOptions): Promise<Endpoint>;
  /** POST /endpoints — buat; endpoint_config_version = 1. */
  createEndpoint(body: EndpointConfig, options?: RequestOptions): Promise<Endpoint>;
  /** PUT /endpoints/{id} — versi baru; versi lama tetap utuh (V-03). */
  updateEndpoint(id: string, body: EndpointConfig, options?: RequestOptions): Promise<Endpoint>;
  /** POST /endpoints/{id}/aktifkan — tanpa dialog K-20. */
  aktifkanEndpoint(id: string, options?: RequestOptions): Promise<Endpoint>;
  /** GET /endpoints/{id}/pratinjau-nonaktif — dampak K-20 sebelum menonaktifkan. */
  pratinjauNonaktifkanEndpoint(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /endpoints/{id}/nonaktifkan — K-20, alasan wajib. */
  nonaktifkanEndpoint(id: string, alasan: string, options?: RequestOptions): Promise<HasilK20>;
  /** GET /secrets — nama secret saja; nilainya tidak pernah dikirim server (US-02). */
  listSecrets(options?: RequestOptions): Promise<SecretRingkas[]>;
  /** PUT /secrets/{nama} — simpan atau ganti nilai (write-only, 204 tanpa isi). */
  putSecret(nama: string, nilai: string, options?: RequestOptions): Promise<void>;
  /** DELETE /secrets/{nama} — 409 `secret_dipakai` selama provider aktif merujuknya. */
  deleteSecret(nama: string, options?: RequestOptions): Promise<void>;
  /** GET /clients — platform admin melihat semua; client_owner hanya clientnya. */
  listClients(options?: RequestOptions): Promise<Client[]>;
  /** GET /clients/{id} — detail untuk layar client. */
  getClient(id: string, options?: RequestOptions): Promise<Client>;
  /** POST /clients — hanya platform admin. */
  addClient(body: ClientConfig, options?: RequestOptions): Promise<Client>;
  /** PUT /clients/{id} — `alasan` wajib saat limiter berubah. */
  updateClient(id: string, body: ClientConfig, options?: RequestOptions): Promise<Client>;
  /** GET /clients/{id}/endpoints — penugasan saat ini (platform admin); id terurut naik. */
  getClientEndpoints(clientId: string, options?: RequestOptions): Promise<ClientEndpoints>;
  /** PUT /clients/{id}/endpoints — set lengkap menggantikan penugasan; set kosong mencabut semuanya. */
  setClientEndpoints(
    clientId: string,
    body: ClientEndpoints,
    options?: RequestOptions,
  ): Promise<Client>;
  /** POST /clients/{id}/aktifkan — tanpa dialog K-20 (bagian 3a.1). */
  aktifkanClient(id: string, options?: RequestOptions): Promise<Client>;
  /** GET /clients/{id}/pratinjau-nonaktif — pratinjau dampak K-20. */
  pratinjauNonaktifClient(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /clients/{id}/nonaktifkan — K-20 dengan alasan. */
  nonaktifkanClient(id: string, alasan: string, options?: RequestOptions): Promise<HasilK20>;
  /** GET /clients/{id}/credentials — hash tidak pernah dikirim. */
  listCredentials(clientId: string, options?: RequestOptions): Promise<Credential[]>;
  /** POST /clients/{id}/credentials — secret di jawaban hanya tampil sekali. */
  createCredential(
    clientId: string,
    body: CredentialCreate,
    options?: RequestOptions,
  ): Promise<CredentialSecret>;
  /** GET /credentials/{id}/pratinjau-cabut — pratinjau dampak K-20. */
  pratinjauCabutCredential(id: string, options?: RequestOptions): Promise<PratinjauK20>;
  /** POST /credentials/{id}/cabut — K-20 dengan alasan; pencabutan tidak bisa dibatalkan. */
  cabutCredential(id: string, alasan: string, options?: RequestOptions): Promise<Credential>;
  /** GET /clients/{id}/webhook — 404 berarti belum pernah diatur (layar menganggapnya kosong). */
  getWebhookConfig(clientId: string, options?: RequestOptions): Promise<WebhookConfig>;
  /**
   * PUT /clients/{id}/webhook — selalu wajib https. Host di allowlist aktif hanya dicek saat simpan
   * bila `aktif` true (aktif false disimpan tanpa cek itu), dan selalu dicek saat kirim.
   */
  putWebhookConfig(
    clientId: string,
    body: WebhookConfigPut,
    options?: RequestOptions,
  ): Promise<WebhookConfig>;
  /** GET /clients/{id}/webhook/log — halaman pertama saja; skema tidak memberi kursor berikutnya. */
  listWebhookLog(
    clientId: string,
    query?: { hasil?: string },
    options?: RequestOptions,
  ): Promise<WebhookLog[]>;
  /** POST /clients/{id}/webhook/rotasi-secret — secret baru, tampil sekali. */
  rotateWebhookSecret(clientId: string, options?: RequestOptions): Promise<WebhookSecret>;
  /** GET /webhook-allowlist — global list, platform admin only. */
  listWebhookAllowlist(options?: RequestOptions): Promise<AllowlistEntry[]>;
  /**
   * PUT /webhook-allowlist/{domain} — upsert. The contract has no reason field: the server writes
   * its own audit text. `domain` is encoded by the path template, so pass it raw.
   */
  putWebhookAllowlistEntry(
    domain: string,
    body: AllowlistPut,
    options?: RequestOptions,
  ): Promise<AllowlistEntry>;
  /** DELETE /webhook-allowlist/{domain} — idempotent (204 even when the row is already gone). */
  deleteWebhookAllowlistEntry(domain: string, options?: RequestOptions): Promise<void>;
  /**
   * GET /dashboard — traffic & issue aggregates from PostgreSQL + live Redis account health.
   */
  getDashboard(
    params: RentangDashboard | DashboardQueryParams,
    options?: RequestOptions,
  ): Promise<Dashboard>;
  /** GET /users: platform admin only; urut username. */
  listUsers(options?: RequestOptions): Promise<PenggunaAdmin[]>;
  /** GET /users/{id}. */
  getUser(id: string, options?: RequestOptions): Promise<PenggunaAdmin>;
  /** POST /users: 201; `password_sementara` hanya ada di jawaban ini. */
  createUser(body: PenggunaBuatRequest, options?: RequestOptions): Promise<PenggunaBuatHasil>;
  /** POST /users/{id}/password/reset: kata sandi sementara baru, tampil sekali. */
  resetUserPassword(
    id: string,
    alasan: string,
    options?: RequestOptions,
  ): Promise<PasswordSementara>;
  /** POST /users/{id}/peran: satu admin boleh memberi peran apa pun, dirinya sendiri termasuk. */
  grantUserRole(
    id: string,
    body: PenggunaBeriPeranRequest,
    options?: RequestOptions,
  ): Promise<PenggunaAdmin>;
  /** POST /users/{id}/peran/{peran}/cabut. */
  revokeUserRole(
    id: string,
    peran: Peran,
    alasan: string,
    options?: RequestOptions,
  ): Promise<PenggunaAdmin>;
  /** POST /users/{id}/nonaktifkan: semua sesi pengguna berakhir. */
  nonaktifkanUser(id: string, alasan: string, options?: RequestOptions): Promise<PenggunaAdmin>;
  /** POST /users/{id}/aktifkan. */
  aktifkanUser(id: string, alasan: string, options?: RequestOptions): Promise<PenggunaAdmin>;
  /** POST /users/{id}/mfa/reset: 204; MFA, kode pemulihan, dan semua sesi pengguna dihapus. */
  resetUserMfa(id: string, alasan: string, options?: RequestOptions): Promise<void>;
  /** POST /users/{id}/sso/lepas: 204. */
  unlinkUserSso(id: string, alasan: string, options?: RequestOptions): Promise<void>;
  /** POST /auth/me/password: 204; semua peran, termasuk akun dengan kata sandi sementara. */
  gantiPasswordMandiri(body: GantiPasswordRequest, options?: RequestOptions): Promise<void>;
  /** GET /alert/ambang — the five alert thresholds in a fixed order (PA and operator). */
  listAlertThresholds(options?: RequestOptions): Promise<AmbangAlert[]>;
  /** PUT /alert/ambang/{nama} — platform admin with the MFA guard; `alasan` is required. */
  updateAlertThreshold(
    nama: AmbangAlertNama,
    body: AmbangAlertPut,
    options?: RequestOptions,
  ): Promise<AmbangAlert>;
}

/** A 401 from any endpoint ends the shell session; screens do not each need their own wiring. */
function announce401(response: Response): void {
  if (response.status === 401 && typeof window !== 'undefined') {
    window.dispatchEvent(new Event(SESI_BERAKHIR_EVENT));
  }
}

/**
 * 403 `ganti_password_diperlukan`: akun masih memegang kata sandi sementara, jadi setiap operasi
 * ditolak sampai `gantiPasswordMandiri`. Shell mendengarnya dan membuka layar ganti kata sandi.
 */
export const GANTI_PASSWORD_EVENT = 'pr:ganti-password-diperlukan';

function announceGantiPassword(response: Response, error: unknown): void {
  if (response.status !== 403 || typeof window === 'undefined') return;
  const code = error && typeof error === 'object' ? (error as { code?: unknown }).code : undefined;
  if (code === 'password_change_required') window.dispatchEvent(new Event(GANTI_PASSWORD_EVENT));
}

/** `Retry-After` is either delta-seconds or an HTTP date; screens only show whole seconds. */
function retryAfterFrom(response: Response): number | null {
  const raw = response.headers.get('Retry-After')?.trim();
  if (!raw) return null;
  if (/^\d+$/.test(raw)) return Number(raw);
  const at = Date.parse(raw);
  return Number.isFinite(at) ? Math.max(0, Math.ceil((at - Date.now()) / 1000)) : null;
}

function problemFrom(status: number, body: unknown): Problem | null {
  if (body && typeof body === 'object') {
    const obj = body as Record<string, unknown>;
    return {
      title: typeof obj.title === 'string' ? obj.title : undefined,
      status,
      code: typeof obj.code === 'string' ? obj.code : undefined,
      // `detail` is an English sentence and never carries an input value or secret (R-16); the 409
      // `secret_in_use` body names the providers in it. State conflicts put a machine type in `errors`.
      detail: typeof obj.detail === 'string' ? obj.detail : undefined,
      errors: Array.isArray(obj.errors) ? (obj.errors as ValidasiErrorAdmin[]) : undefined,
    };
  }
  return null;
}

function filenameFrom(disposition: string | null): string {
  if (!disposition) return 'ekspor-log.csv';
  const utf8 = /filename\*=UTF-8''([^;]+)/i.exec(disposition);
  if (utf8?.[1]) return decodeURIComponent(utf8[1]);
  const plain = /filename="?([^";]+)"?/i.exec(disposition);
  return plain?.[1] ?? 'ekspor-log.csv';
}

function digestFrom(header: string | null): string | null {
  if (!header) return null;
  const match = /sha-256=([^,\s]+)/i.exec(header);
  return match?.[1] ?? null;
}

/** Any screen's 401 means the shell's session is gone; the client announces it once, here. */
export const SESI_BERAKHIR_EVENT = 'pr:sesi-berakhir';

export function createApiClient(options: ApiClientOptions = {}): ApiClient {
  const origin =
    options.origin ??
    import.meta.env.VITE_ADMIN_API_BASE ??
    globalThis.location?.origin ??
    'http://localhost';
  const client = createClient<paths>({
    baseUrl: origin,
    fetch: options.fetch,
    // The session cookie is `HttpOnly` + `SameSite=Strict` (ADR-0003 rev 5 3.6 option A), so
    // same-origin `include` keeps it flowing without exposing the token to JavaScript.
    credentials: 'include',
    cache: 'no-store',
    headers: {
      Accept: 'application/json',
      // R-16: every admin read is `no-store`; ask intermediaries not to reuse it either.
      'Cache-Control': 'no-store',
    },
  });
  const headers = (opts: RequestOptions): Record<string, string> =>
    opts.alasan === undefined ? {} : { 'X-Alasan': opts.alasan };

  const ok = <T>(result: { data?: T; error?: unknown; response: Response }): T => {
    if (!result.response.ok) {
      announce401(result.response);
      announceGantiPassword(result.response, result.error);
      throw new ApiError(
        result.response.status,
        problemFrom(result.response.status, result.error),
        retryAfterFrom(result.response),
      );
    }
    return result.data as T;
  };

  return {
    async login(body, opts = {}) {
      const hasil = ok(
        await client.POST(`${ADMIN_PREFIX}/auth/login`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
      return hasil?.langkah ?? null;
    },

    async verifikasiMfa(body, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/mfa`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    getMetodeAuth: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/auth/metode`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    mulaiDaftarMfaMandiri: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/mfa/daftar`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    konfirmasiDaftarMfaMandiri: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/mfa/daftar/konfirmasi`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async nonaktifkanMfaMandiri(body, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/mfa/nonaktifkan`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    tautkanSso: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/sso/tautkan`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async lepasSso(body, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/sso/lepas`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    gantiKodePemulihan: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/mfa/kode-pemulihan`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async verifikasiMfaSesi(body, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/mfa/verifikasi`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    async logout(opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/logout`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    me: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/auth/me`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updatePreferensi: async (body, opts = {}) =>
      ok(
        await client.PATCH(`${ADMIN_PREFIX}/auth/me/preferensi`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getSesi: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/auth/sesi`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    perpanjangSesi: async (opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/sesi/perpanjang`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    cariLog: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/log/cari`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    eksporLogOperasional: async (body, opts = {}) => {
      const result = await client.POST(`${ADMIN_PREFIX}/log/ekspor`, {
        body,
        headers: headers(opts),
        signal: opts.signal,
        parseAs: 'blob',
      });
      if (!result.response.ok) {
        announce401(result.response);
        announceGantiPassword(result.response, result.error);
        throw new ApiError(
          result.response.status,
          problemFrom(result.response.status, result.error),
        );
      }
      return {
        blob: result.data as Blob,
        filename: filenameFrom(result.response.headers.get('Content-Disposition')),
      };
    },

    cariLogNik: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auditor/log/cari-nik`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createArsipRestore: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auditor/arsip/restore`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listArsipRestore: async (params = {}, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/auditor/arsip/restore`, {
          params: { query: params },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listProvidersAuditor: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/auditor/providers`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    bukaPayload: async (body, opts = {}) => {
      const result = await client.POST(`${ADMIN_PREFIX}/auditor/payload`, {
        body,
        headers: headers(opts),
        signal: opts.signal,
      });
      const view = ok(result);
      // The payload is only safe to render if the *answer* is uncacheable (R-16).
      const cacheControl = result.response.headers.get('Cache-Control') ?? '';
      if (!/\bno-store\b/i.test(cacheControl)) {
        throw new ApiError(502, {
          status: 502,
          code: 'payload_not_no_store',
          title: 'Payload response is cacheable',
        });
      }
      return view;
    },

    eksporLog: async (body, opts = {}) => {
      const result = await client.POST(`${ADMIN_PREFIX}/auditor/log/ekspor`, {
        body,
        headers: headers(opts),
        signal: opts.signal,
        parseAs: 'blob',
      });
      if (!result.response.ok) {
        announce401(result.response);
        announceGantiPassword(result.response, result.error);
        throw new ApiError(
          result.response.status,
          problemFrom(result.response.status, result.error),
        );
      }
      return {
        blob: result.data as Blob,
        filename: filenameFrom(result.response.headers.get('Content-Disposition')),
        digest: digestFrom(result.response.headers.get('Repr-Digest')),
      };
    },

    cariAuditAkses: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/auditor/audit-akses/cari`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    kuota: async (upstreamPoolId, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/kuota`, {
          params: { query: upstreamPoolId ? { upstream_pool_id: upstreamPoolId } : {} },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    upstreamPools: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/upstream-pools`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getUpstreamPool: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/upstream-pools/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createUpstreamPool: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/upstream-pools`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateUpstreamPool: async (id, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/upstream-pools/{id}`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanProvider: async (id, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/providers/{id}/aktifkan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    pratinjauNonaktifProvider: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/providers/{id}/pratinjau-nonaktif`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanProvider: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/providers/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanUpstreamPool: async (id, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/upstream-pools/{id}/aktifkan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getUpstreamPoolKesehatan: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/upstream-pools/{id}/kesehatan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listUpstreamPoolSecrets: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/upstream-pools/{id}/secrets`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async putUpstreamPoolSecret(id, nama, nilai, opts = {}) {
      ok(
        await client.PUT(`${ADMIN_PREFIX}/upstream-pools/{id}/secrets/{nama}`, {
          params: { path: { id, nama } },
          body: { nilai },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    async deleteUpstreamPoolSecret(id, nama, opts = {}) {
      ok(
        await client.DELETE(`${ADMIN_PREFIX}/upstream-pools/{id}/secrets/{nama}`, {
          params: { path: { id, nama } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    pratinjauNonaktifUpstreamPool: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/upstream-pools/{id}/pratinjau-nonaktif`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanUpstreamPool: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/upstream-pools/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listDownstreamPools: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/downstream-pools`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getDownstreamPool: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/downstream-pools/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createDownstreamPool: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/downstream-pools`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateDownstreamPool: async (id, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/downstream-pools/{id}`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanDownstreamPool: async (id, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/downstream-pools/{id}/aktifkan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    pratinjauNonaktifDownstreamPool: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/downstream-pools/{id}/pratinjau-nonaktif`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanDownstreamPool: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/downstream-pools/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listProviders: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/providers`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getProvider: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/providers/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createProvider: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/providers`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateProvider: async (id, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/providers/{id}`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listEndpoints: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/endpoints`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getEndpoint: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/endpoints/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createEndpoint: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/endpoints`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateEndpoint: async (id, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/endpoints/{id}`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanEndpoint: async (id, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/endpoints/{id}/aktifkan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    pratinjauNonaktifkanEndpoint: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/endpoints/{id}/pratinjau-nonaktif`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanEndpoint: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/endpoints/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listSecrets: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/secrets`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async putSecret(nama, nilai, opts = {}) {
      ok(
        await client.PUT(`${ADMIN_PREFIX}/secrets/{nama}`, {
          params: { path: { nama } },
          body: { nilai },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    async deleteSecret(nama, opts = {}) {
      ok(
        await client.DELETE(`${ADMIN_PREFIX}/secrets/{nama}`, {
          params: { path: { nama } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },
    listClients: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getClient: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    addClient: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/clients`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateClient: async (id, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/clients/{id}`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getClientEndpoints: async (clientId, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}/endpoints`, {
          params: { path: { id: clientId } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    setClientEndpoints: async (clientId, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/clients/{id}/endpoints`, {
          params: { path: { id: clientId } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanClient: async (id, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/clients/{id}/aktifkan`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    pratinjauNonaktifClient: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}/pratinjau-nonaktif`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanClient: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/clients/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listCredentials: async (clientId, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}/credentials`, {
          params: { path: { id: clientId } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createCredential: async (clientId, body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/clients/{id}/credentials`, {
          params: { path: { id: clientId } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    pratinjauCabutCredential: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/credentials/{id}/pratinjau-cabut`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    cabutCredential: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/credentials/{id}/cabut`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getWebhookConfig: async (clientId, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}/webhook`, {
          params: { path: { id: clientId } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    putWebhookConfig: async (clientId, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/clients/{id}/webhook`, {
          params: { path: { id: clientId } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listWebhookLog: async (clientId, query = {}, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/clients/{id}/webhook/log`, {
          params: {
            path: { id: clientId },
            query: query.hasil ? { hasil: query.hasil } : {},
          },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    rotateWebhookSecret: async (clientId, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/clients/{id}/webhook/rotasi-secret`, {
          params: { path: { id: clientId } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    listWebhookAllowlist: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/webhook-allowlist`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    putWebhookAllowlistEntry: async (domain, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/webhook-allowlist/{domain}`, {
          params: { path: { domain } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async deleteWebhookAllowlistEntry(domain, opts = {}) {
      ok(
        await client.DELETE(`${ADMIN_PREFIX}/webhook-allowlist/{domain}`, {
          params: { path: { domain } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    listUsers: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/users`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    getUser: async (id, opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/users/{id}`, {
          params: { path: { id } },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    createUser: async (body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    resetUserPassword: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/password/reset`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    grantUserRole: async (id, body, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/peran`, {
          params: { path: { id } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    revokeUserRole: async (id, peran, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/peran/{peran}/cabut`, {
          params: { path: { id, peran } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    nonaktifkanUser: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/nonaktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    aktifkanUser: async (id, alasan, opts = {}) =>
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/aktifkan`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    async resetUserMfa(id, alasan, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/mfa/reset`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    async unlinkUserSso(id, alasan, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/users/{id}/sso/lepas`, {
          params: { path: { id } },
          body: { alasan },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    async gantiPasswordMandiri(body, opts = {}) {
      ok(
        await client.POST(`${ADMIN_PREFIX}/auth/me/password`, {
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    getDashboard: async (params, opts = {}) => {
      const query: DashboardQueryParams = typeof params === 'string' ? { rentang: params } : params;
      return ok(
        await client.GET(`${ADMIN_PREFIX}/dashboard`, {
          params: { query },
          headers: headers(opts),
          signal: opts.signal,
        }),
      );
    },

    listAlertThresholds: async (opts = {}) =>
      ok(
        await client.GET(`${ADMIN_PREFIX}/alert/ambang`, {
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),

    updateAlertThreshold: async (nama, body, opts = {}) =>
      ok(
        await client.PUT(`${ADMIN_PREFIX}/alert/ambang/{nama}`, {
          params: { path: { nama } },
          body,
          headers: headers(opts),
          signal: opts.signal,
        }),
      ),
  };
}

/** App-wide client (same-origin). Screens accept an override in props for tests. */
export const api = createApiClient();

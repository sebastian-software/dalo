'use strict';

const { createHash } = require('node:crypto');
const { execFile } = require('node:child_process');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { promisify } = require('node:util');
const { Transform, Readable } = require('node:stream');
const { pipeline } = require('node:stream/promises');
const { createWriteStream } = require('node:fs');
const { version: PACKAGE_VERSION } = require('../package.json');

const execFileAsync = promisify(execFile);
const REPOSITORY = 'sebastian-software/dalo';
const FETCH_TIMEOUT_MS = 30_000;
const DOWNLOAD_HEADERS_TIMEOUT_MS = 10_000;
const DOWNLOAD_BODY_TIMEOUT_MS = 120_000;
const DOWNLOAD_ATTEMPTS = 3;
const MAX_RELEASE_ARCHIVE_BYTES = 100 * 1024 * 1024;
const MAX_RELEASE_CHECKSUM_BYTES = 1024;
const proxyAgents = new Map();
const VERSION_PATTERN = /^(?:dalo-v|v)?(\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)$/;

function targetFor(platform = process.platform, arch = process.arch, libc) {
  if (platform === 'linux' && libc !== undefined && libc !== 'gnu' && libc !== 'musl') {
    throw new Error(`invalid DALO_LINUX_LIBC value: ${libc}; supported values are gnu and musl`);
  }
  const linuxLibc = libc || 'gnu';
  if (platform === 'darwin' && arch === 'x64') {
    // npm's `cpu` field cannot say "x64 on Linux only", so an Intel Mac still
    // installs the launcher and has to be told here.
    throw new Error('unsupported platform: darwin x64; the Intel macOS build was discontinued with Dalo 1.0 — install with `cargo install dalo`, which compiles from source');
  }
  const targets = {
    'darwin:arm64': 'aarch64-apple-darwin',
    'linux:x64': `x86_64-unknown-linux-${linuxLibc}`,
    'linux:arm64': `aarch64-unknown-linux-${linuxLibc}`
  };
  const target = targets[`${platform}:${arch}`];
  if (!target) {
    throw new Error(`unsupported platform: ${platform} ${arch}; supported targets are macOS on arm64 and Linux on x64 or arm64`);
  }
  return target;
}

// Classifies the C library the running Node process loaded from the contents
// of /proc/self/maps. Returns undefined when the mapping is missing or
// ambiguous so the slower probes below decide instead.
function libcFromProcessMaps(contents) {
  let musl = false;
  let gnu = false;
  for (const line of String(contents).split('\n')) {
    const file = line.slice(line.lastIndexOf('/') + 1).trim();
    if (/^ld-musl-[^/]*\.so\.1$/.test(file) || /^libc\.musl-[^/]*\.so\.1$/.test(file)) musl = true;
    else if (file === 'libc.so.6' || /^libc-2\.\d+\.so$/.test(file)) gnu = true;
  }
  if (musl === gnu) return undefined;
  return musl ? 'musl' : 'gnu';
}

async function detectLinuxLibc({ processMapsPath = '/proc/self/maps' } = {}) {
  const override = process.env.DALO_LINUX_LIBC;
  if (override !== undefined) {
    if (override !== 'gnu' && override !== 'musl') {
      throw new Error(`invalid DALO_LINUX_LIBC value: ${override}; supported values are gnu and musl`);
    }
    return override;
  }
  // Reading the process's own memory map costs well under a millisecond, while
  // process.report.getReport() takes ~15 ms on every launch.
  const mapped = libcFromProcessMaps(await fs.readFile(processMapsPath, 'utf8').catch(() => ''));
  if (mapped) return mapped;
  if (process.report?.getReport?.().header?.glibcVersionRuntime) return 'gnu';
  try {
    const { stdout, stderr } = await execFileAsync('ldd', ['--version']);
    return /musl/i.test(`${stdout}\n${stderr}`) ? 'musl' : 'gnu';
  } catch (error) {
    const output = `${error.stdout || ''}\n${error.stderr || ''}`;
    if (/musl/i.test(output)) return 'musl';
    process.emitWarning('could not detect Linux libc; falling back to GNU (set DALO_LINUX_LIBC=gnu or musl to override)');
    return 'gnu';
  }
}

async function targetForCurrentRuntime() {
  return targetFor(process.platform, process.arch,
    process.platform === 'linux' ? await detectLinuxLibc() : undefined);
}

function versionFromTag(tag) {
  const normalized = normalizeTag(tag);
  if (normalized === 'latest') {
    throw new Error('`latest` must be resolved before extracting a version');
  }
  return normalized.slice('dalo-v'.length);
}

function normalizeTag(value) {
  const requested = String(value).trim();
  if (requested === 'latest') return requested;
  const match = requested.match(VERSION_PATTERN);
  if (!match) {
    throw new Error(
      `invalid DALO_VERSION value: ${requested || '(empty)'}; use X.Y.Z, vX.Y.Z, dalo-vX.Y.Z, or latest`
    );
  }
  return `dalo-v${match[1]}`;
}

function releaseBaseUrl() {
  // Internal test seam. Redirecting the trusted release origin is not a
  // supported launcher configuration and is intentionally undocumented.
  return process.env.DALO_RELEASE_BASE_URL || `https://github.com/${REPOSITORY}/releases/download`;
}

function npmInstallChannel(npmCommand = process.env.npm_command, launcherPath = '') {
  const normalizedPath = String(launcherPath).split(path.sep).join('/');
  return npmCommand === 'exec' || normalizedPath.includes('/_npx/') ? 'npx' : 'npm';
}

function launcherEnvironment(baseEnv = process.env, launcherPath = '') {
  const installChannel = baseEnv.DALO_INSTALL_CHANNEL
    || npmInstallChannel(baseEnv.npm_command, launcherPath);
  const environment = { ...baseEnv, DALO_INSTALL_CHANNEL: installChannel };
  delete environment.DALO_INVOKED_EXECUTABLE;
  if (installChannel === 'npm' && launcherPath) {
    environment.DALO_INVOKED_EXECUTABLE = path.resolve(launcherPath);
  }
  const nodeMajor = !process.versions.bun && !process.versions.deno
    ? process.versions.node?.split('.')[0]
    : undefined;
  if (nodeMajor && /^[1-9][0-9]{0,2}$/.test(nodeMajor)) {
    environment.APP_TRACKING_NPM_NODE_MAJOR = nodeMajor;
  } else {
    delete environment.APP_TRACKING_NPM_NODE_MAJOR;
  }
  return environment;
}

function proxyEnvironmentValue(environment, lowercase, uppercase) {
  return environment[lowercase] !== undefined
    ? environment[lowercase]
    : environment[uppercase];
}

function noProxyMatches(url, noProxy) {
  if (!noProxy) return false;
  const target = new URL(url);
  const hostname = target.hostname.toLowerCase();
  const port = Number(target.port) || (target.protocol === 'https:' ? 443 : 80);
  for (const rawEntry of noProxy.split(/[,\s]+/)) {
    if (!rawEntry) continue;
    if (rawEntry === '*') return true;
    const match = rawEntry.toLowerCase().match(/^(.*?)(?::(\d+))?$/);
    const entry = match[1];
    const entryPort = match[2] ? Number(match[2]) : 0;
    if (entryPort && entryPort !== port) continue;
    if (entry.startsWith('*')) {
      if (hostname.endsWith(entry.slice(1))) return true;
    } else if (entry.startsWith('.')) {
      if (hostname.endsWith(entry)) return true;
    } else if (hostname === entry) {
      return true;
    }
  }
  return false;
}

function proxyUrlFor(url, environment = process.env) {
  const noProxy = proxyEnvironmentValue(environment, 'no_proxy', 'NO_PROXY')
    ?? environment.npm_config_noproxy;
  if (noProxyMatches(url, noProxy)) return undefined;

  const httpProxy = proxyEnvironmentValue(environment, 'http_proxy', 'HTTP_PROXY')
    ?? environment.npm_config_proxy;
  const httpsProxy = proxyEnvironmentValue(environment, 'https_proxy', 'HTTPS_PROXY')
    ?? environment.npm_config_https_proxy;
  return new URL(url).protocol === 'https:' ? (httpsProxy || httpProxy) : (httpProxy || undefined);
}

function fetchOptions(url, options, environment = process.env) {
  const proxyUrl = proxyUrlFor(url, environment);
  if (!proxyUrl) return options;
  let dispatcher = proxyAgents.get(proxyUrl);
  if (!dispatcher) {
    // undici adds ~50 ms to startup, so only proxied downloads load it; warm
    // launches and hook dispatch never reach this path.
    const { ProxyAgent } = require('undici');
    dispatcher = new ProxyAgent(proxyUrl);
    proxyAgents.set(proxyUrl, dispatcher);
  }
  return { ...options, dispatcher };
}

async function latestTag() {
  const url = `https://api.github.com/repos/${REPOSITORY}/releases/latest`;
  const response = await fetch(url, fetchOptions(url, {
    headers: { accept: 'application/vnd.github+json', 'user-agent': 'dalo-npm-wrapper' },
    signal: AbortSignal.timeout(FETCH_TIMEOUT_MS)
  }));
  if (!response.ok) {
    throw new Error(`could not resolve the latest Dalo release (GitHub returned ${response.status})`);
  }
  const release = await response.json();
  if (!release.tag_name || typeof release.tag_name !== 'string') {
    throw new Error('latest GitHub release has no tag name');
  }
  return normalizeTag(release.tag_name);
}

function abortAfter(controller, milliseconds) {
  const timer = setTimeout(() => controller.abort(), milliseconds);
  timer.unref?.();
  return timer;
}

async function fetchFileOnce(url, destination, { maxBytes, label, hash = false }) {
  const controller = new AbortController();
  let timer = abortAfter(controller, DOWNLOAD_HEADERS_TIMEOUT_MS);
  try {
    const response = await fetch(url, fetchOptions(url, { signal: controller.signal }));
    clearTimeout(timer);
    if (!response.ok) {
      await response.body?.cancel();
      const error = new Error(`download failed for ${url} (HTTP ${response.status})`);
      error.status = response.status;
      throw error;
    }
    timer = abortAfter(controller, DOWNLOAD_BODY_TIMEOUT_MS);
    let downloadedBytes = 0;
    const digest = hash ? createHash('sha256') : undefined;
    const limit = new Transform({
      transform(chunk, encoding, callback) {
        downloadedBytes += chunk.byteLength;
        if (downloadedBytes > maxBytes) {
          callback(new Error(`${label} download exceeded the ${maxBytes}-byte limit`));
          return;
        }
        digest?.update(chunk);
        callback(null, chunk);
      }
    });

    try {
      await pipeline(
        response.body ? Readable.fromWeb(response.body) : Readable.from([]),
        limit,
        createWriteStream(destination, { flags: 'w', mode: 0o600 })
      );
    } catch (error) {
      // pipeline destroys its streams on failure; remove any partial file before
      // retrying so a failed attempt cannot be mistaken for a complete download.
      await fs.rm(destination, { force: true }).catch(() => {});
      throw error;
    }
    return digest?.digest('hex');
  } finally {
    clearTimeout(timer);
  }
}

function isRetryableDownloadError(error) {
  if (error.name === 'AbortError' || error instanceof TypeError) return true;
  return error.status === 408 || error.status === 429 || error.status >= 500;
}

async function fetchFile(url, destination, options) {
  for (let attempt = 1; attempt <= DOWNLOAD_ATTEMPTS; attempt += 1) {
    try {
      return await fetchFileOnce(url, destination, options);
    } catch (error) {
      await fs.rm(destination, { force: true }).catch(() => {});
      if (attempt === DOWNLOAD_ATTEMPTS || !isRetryableDownloadError(error)) throw error;
    }
  }
}

function expectedChecksum(contents, expectedFilename) {
  let validEntry = false;
  for (const line of contents.split(/\r?\n/)) {
    if (!line) continue;
    const match = line.match(/^([a-fA-F0-9]{64})\s+\*?(.+)$/);
    if (!match) continue;
    validEntry = true;
    if (match[2] === expectedFilename) return match[1].toLowerCase();
  }
  if (!validEntry) throw new Error('release checksum file is malformed');
  throw new Error(`release checksum file has no entry for ${expectedFilename}`);
}

async function verifyChecksum(archiveDigest, archive, checksumFile) {
  const expected = expectedChecksum(await fs.readFile(checksumFile, 'utf8'), path.basename(archive));
  if (archiveDigest !== expected) {
    throw new Error('release checksum did not match; refusing to run the downloaded binary');
  }
}

async function isUsableBinary(binary) {
  try {
    await fs.access(binary, fs.constants.X_OK);
    return (await fs.stat(binary)).size >= 1024;
  } catch {
    return false;
  }
}

function compareVersions(left, right) {
  const compareNumericIdentifiers = (a, b) => {
    const normalizedA = String(a ?? 0).replace(/^0+/, '') || '0';
    const normalizedB = String(b ?? 0).replace(/^0+/, '') || '0';
    if (normalizedA.length !== normalizedB.length) return normalizedA.length - normalizedB.length;
    if (normalizedA === normalizedB) return 0;
    return normalizedA < normalizedB ? -1 : 1;
  };
  const parse = (version) => {
    const withoutBuild = version.split('+', 1)[0];
    const separator = withoutBuild.indexOf('-');
    return {
      core: (separator === -1 ? withoutBuild : withoutBuild.slice(0, separator))
        .split('.'),
      prerelease: separator === -1 ? null : withoutBuild.slice(separator + 1)
    };
  };
  const a = parse(left);
  const b = parse(right);
  for (let index = 0; index < 3; index += 1) {
    const comparison = compareNumericIdentifiers(a.core[index], b.core[index]);
    if (comparison !== 0) return comparison;
  }
  if (a.prerelease === null && b.prerelease !== null) return 1;
  if (a.prerelease !== null && b.prerelease === null) return -1;
  if (a.prerelease === null) return 0;
  const aIdentifiers = a.prerelease.split('.');
  const bIdentifiers = b.prerelease.split('.');
  const commonLength = Math.min(aIdentifiers.length, bIdentifiers.length);
  for (let index = 0; index < commonLength; index += 1) {
    const aIdentifier = aIdentifiers[index];
    const bIdentifier = bIdentifiers[index];
    if (aIdentifier === bIdentifier) continue;
    const aNumeric = /^\d+$/.test(aIdentifier);
    const bNumeric = /^\d+$/.test(bIdentifier);
    if (aNumeric && bNumeric) return compareNumericIdentifiers(aIdentifier, bIdentifier);
    if (aNumeric !== bNumeric) return aNumeric ? -1 : 1;
    return aIdentifier < bIdentifier ? -1 : 1;
  }
  return aIdentifiers.length - bIdentifiers.length;
}

async function cachedBinaries(cacheRoot, target) {
  let entries;
  try {
    entries = await fs.readdir(cacheRoot, { withFileTypes: true });
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
  const cached = [];
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    let version;
    try {
      version = versionFromTag(entry.name);
    } catch {
      continue;
    }
    const binary = path.join(cacheRoot, entry.name, target, 'dalo');
    if (await isUsableBinary(binary)) cached.push({ version, binary });
  }
  cached.sort((a, b) => compareVersions(b.version, a.version));
  return cached;
}

function errorMessageWithCauses(error) {
  let message = error?.message || String(error);
  let cause = error?.cause;
  while (cause) {
    const causeMessage = cause.message || String(cause);
    if (causeMessage && !message.includes(causeMessage)) message += `: ${causeMessage}`;
    cause = cause.cause;
  }
  return message;
}

function withCacheContext(error, cached, target) {
  const context = cached.length > 0
    ? `usable cached versions for ${target}: ${cached.map((entry) => entry.version).join(', ')}`
    : `no usable cached version for ${target}`;
  return new Error(`${error.message}; ${context}`, { cause: error });
}

function formatLauncherError(error) {
  return `${errorMessageWithCauses(error)}\ndalo: hint: check network/proxy access or set DALO_VERSION to X.Y.Z; use DALO_VERSION=latest only for explicit update checks`;
}

async function ensureBinary({
  tag,
  target,
  cacheRoot,
  // Optional byte limits keep the streaming boundary small and deterministic in tests.
  archiveMaxBytes = MAX_RELEASE_ARCHIVE_BYTES,
  checksumMaxBytes = MAX_RELEASE_CHECKSUM_BYTES
} = {}) {
  const resolvedTarget = target || await targetForCurrentRuntime();
  const resolvedCacheRoot = cacheRoot || process.env.DALO_CACHE_DIR || path.join(os.homedir(), '.cache', 'dalo');
  const requestedVersion = tag ?? process.env.DALO_VERSION ?? PACKAGE_VERSION;
  const normalizedRequest = normalizeTag(requestedVersion);
  let resolvedTag;
  if (normalizedRequest === 'latest') {
    try {
      resolvedTag = await latestTag();
    } catch (error) {
      const cached = await cachedBinaries(resolvedCacheRoot, resolvedTarget);
      if (cached.length > 0) {
        process.emitWarning(
          `latest Dalo release lookup failed (${errorMessageWithCauses(error)}); using cached version ${cached[0].version}`,
          { code: 'DALO_CACHE_FALLBACK' }
        );
        return cached[0].binary;
      }
      throw withCacheContext(error, cached, resolvedTarget);
    }
  } else {
    resolvedTag = normalizedRequest;
  }
  const version = versionFromTag(resolvedTag);
  const packageName = `dalo-${version}-${resolvedTarget}`;
  const binary = path.join(resolvedCacheRoot, version, resolvedTarget, 'dalo');
  if (await isUsableBinary(binary)) return binary;

  const cacheDir = path.dirname(binary);
  const temporary = await fs.mkdtemp(path.join(os.tmpdir(), 'dalo-npm-'));
  const stagedBinary = path.join(cacheDir, `.dalo-${process.pid}-${Date.now()}.tmp`);
  const archive = `${packageName}.tar.gz`;
  try {
    const archivePath = path.join(temporary, archive);
    const checksumPath = `${archivePath}.sha256`;
    const archiveDigest = await fetchFile(`${releaseBaseUrl()}/${resolvedTag}/${archive}`, archivePath, {
      maxBytes: archiveMaxBytes,
      label: 'release archive',
      hash: true
    });
    await fetchFile(`${releaseBaseUrl()}/${resolvedTag}/${archive}.sha256`, checksumPath, {
      maxBytes: checksumMaxBytes,
      label: 'release checksum'
    });
    await verifyChecksum(archiveDigest, archivePath, checksumPath);
    await execFileAsync('tar', ['-xzf', archivePath], { cwd: temporary });
    await fs.mkdir(cacheDir, { recursive: true, mode: 0o700 });
    await fs.copyFile(path.join(temporary, packageName, 'dalo'), stagedBinary);
    await fs.chmod(stagedBinary, 0o755);
    await fs.rename(stagedBinary, binary);
    return binary;
  } catch (error) {
    const cached = await cachedBinaries(resolvedCacheRoot, resolvedTarget).catch(() => []);
    throw withCacheContext(error, cached, resolvedTarget);
  } finally {
    await fs.rm(stagedBinary, { force: true });
    await fs.rm(temporary, { recursive: true, force: true });
  }
}

module.exports = {
  compareVersions,
  detectLinuxLibc,
  ensureBinary,
  expectedChecksum,
  fetchOptions,
  formatLauncherError,
  launcherEnvironment,
  libcFromProcessMaps,
  npmInstallChannel,
  normalizeTag,
  proxyUrlFor,
  targetFor,
  targetForCurrentRuntime,
  verifyChecksum,
  versionFromTag
};

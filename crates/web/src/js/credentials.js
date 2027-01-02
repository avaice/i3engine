// navigator.credentials と Web Authentication（PublicKeyCredential）。要求を確かめて始めるのは credentials.rs
const kCred = Symbol('credential');
const sameBuf = (b) => b.slice().buffer;
const b64url = (b) => N.b64enc(new Uint8Array(b)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const unb64url = (name, v) => {
  v = String(v);
  const b = /^[\w-]*$/.test(v) && v.length % 4 !== 1 ? N.b64dec(v.replace(/-/g, '+').replace(/_/g, '/')) : undefined;
  if (!b) throw dom(`'${name}' contains invalid base64url data.`, 'EncodingError');
  return sameBuf(b);
};

// Web IDL の dictionary への変換。[型, 必ず要るか, 既定値] を名前ごとに並べる
const dictOf = (name, fields) => (v) => {
  if (v !== undefined && v !== null && typeof v !== 'object' && typeof v !== 'function') throw new TypeError(`The provided value is not of type '${name}'.`);
  const out = {};
  for (const [key, type, required, initial] of fields) {
    const given = v === undefined || v === null ? undefined : v[key];
    if (given !== undefined) out[key] = type(given, key);
    else if (required) throw new TypeError(`Failed to read the '${key}' property from '${name}': Required member is undefined.`);
    else if (initial !== undefined) out[key] = typeof initial === 'object' ? [] : initial;
  }
  return out;
};
const idlText = (v) => { if (typeof v === 'symbol') throw new TypeError('Cannot convert a Symbol value to a string'); return String(v); };
const idlBool = (v) => !!v;
const idlUint = (v) => Number(v) >>> 0;
const idlInt = (v) => Number(v) | 0;
const idlBytes = (v, key) => { if (!isBuf(v)) throw new TypeError(`Failed to read the '${key}' property: The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.`); return u8of(v).slice(); };
const idlCoded = (v, key) => unb64url(key, v);
const idlList = (type) => (v, key) => { if (v === null || typeof v !== 'object' && typeof v !== 'function' || typeof v[Symbol.iterator] !== 'function') throw new TypeError(`Failed to read the '${key}' property: The provided value cannot be converted to a sequence.`); return [...v].map((item) => type(item, key)); };
const idlRecord = (type) => (v, key) => { if (Object(v) !== v) throw new TypeError(`Failed to read the '${key}' property: The provided value is not of type 'record'.`); return Object.fromEntries(Reflect.ownKeys(v).filter((k) => Object.getOwnPropertyDescriptor(v, k)?.enumerable).map((k) => [idlText(k), type(v[k], k)])); };
const idlOneOf = (name, values) => (v) => { v = idlText(v); if (!values.includes(v)) throw new TypeError(`The provided value '${v}' is not a valid enum value of type ${name}.`); return v; };

// bytes は、値ではバイト列、JSON では base64url の文字
const publicKeyDicts = (bytes) => {
  const values = dictOf('AuthenticationExtensionsPRFValues', [['first', bytes, true], ['second', bytes]]);
  const extensions = dictOf('AuthenticationExtensionsClientInputs', [
    ['appid', idlText], ['appidExclude', idlText], ['credProps', idlBool],
    ['largeBlob', dictOf('AuthenticationExtensionsLargeBlobInputs', [['read', idlBool], ['support', idlText], ['write', bytes]])],
    ['prf', dictOf('AuthenticationExtensionsPRFInputs', [['eval', values], ['evalByCredential', idlRecord(values)]])],
  ]);
  const descriptors = idlList(dictOf('PublicKeyCredentialDescriptor', [['id', bytes, true], ['transports', idlList(idlText)], ['type', idlText, true]]));
  return {
    creation: dictOf('PublicKeyCredentialCreationOptions', [
      ['attestation', idlText, false, 'none'],
      ['attestationFormats', idlList(idlText), false, []],
      ['authenticatorSelection', dictOf('AuthenticatorSelectionCriteria', [['authenticatorAttachment', idlText], ['requireResidentKey', idlBool, false, false], ['residentKey', idlText], ['userVerification', idlText, false, 'preferred']])],
      ['challenge', bytes, true],
      ['excludeCredentials', descriptors, false, []],
      ['extensions', extensions],
      ['hints', idlList(idlText), false, []],
      ['pubKeyCredParams', idlList(dictOf('PublicKeyCredentialParameters', [['alg', idlInt, true], ['type', idlText, true]])), true],
      ['rp', dictOf('PublicKeyCredentialRpEntity', [['name', idlText, true], ['id', idlText]]), true],
      ['timeout', idlUint],
      ['user', dictOf('PublicKeyCredentialUserEntity', [['name', idlText, true], ['displayName', idlText, true], ['id', bytes, true]]), true],
    ]),
    request: dictOf('PublicKeyCredentialRequestOptions', [
      ['allowCredentials', descriptors, false, []],
      ['challenge', bytes, true],
      ['extensions', extensions],
      ['hints', idlList(idlText), false, []],
      ['rpId', idlText],
      ['timeout', idlUint],
      ['userVerification', idlText, false, 'preferred'],
    ]),
  };
};
const fromBytes = publicKeyDicts(idlBytes), fromJSON = publicKeyDicts(idlCoded);
const idlSignal = (v) => { if (!(v instanceof AbortSignal)) throw new TypeError("Failed to read the 'signal' property: Failed to convert value to 'AbortSignal'."); return v; };
const common = [
  ['mediation', idlOneOf('CredentialMediationRequirement', ['silent', 'optional', 'conditional', 'required']), false, 'optional'],
  ['signal', idlSignal],
];
const creationOptions = dictOf('CredentialCreationOptions', [...common, ['publicKey', fromBytes.creation]]);
const requestOptions = dictOf('CredentialRequestOptions', [...common, ['publicKey', fromBytes.request]]);

class Credential {
  constructor(t, init) { if (t !== tok) illegal(); this[kCred] = init; }
  get id() { return this[kCred].id; }
  get type() { return this[kCred].type; }
  static async isConditionalMediationAvailable() { return false; }
}
class AuthenticatorResponse {
  constructor(t, init) { if (t !== tok) illegal(); this[kCred] = init; }
  get clientDataJSON() { return this[kCred].clientDataJSON; }
}
class AuthenticatorAttestationResponse extends AuthenticatorResponse {
  get attestationObject() { return this[kCred].attestationObject; }
  getTransports() { return [...this[kCred].transports]; }
  getAuthenticatorData() { return this[kCred].authenticatorData.slice(0); }
  getPublicKey() { const key = this[kCred].publicKey; return key && key.slice(0); }
  getPublicKeyAlgorithm() { return this[kCred].publicKeyAlgorithm; }
}
class AuthenticatorAssertionResponse extends AuthenticatorResponse {
  get authenticatorData() { return this[kCred].authenticatorData; }
  get signature() { return this[kCred].signature; }
  get userHandle() { return this[kCred].userHandle; }
}
const kExtensions = Symbol('extensions');
class PublicKeyCredential extends Credential {
  get rawId() { return this[kCred].rawId; }
  get response() { return this[kCred].response; }
  get authenticatorAttachment() { return this[kCred].authenticatorAttachment; }
  getClientExtensionResults() { return cloneT(this[kCred][kExtensions], undefined, ''); }
  toJSON() {
    const { id, rawId, response, authenticatorAttachment, type } = this[kCred], r = response[kCred];
    const json = response instanceof AuthenticatorAttestationResponse
      ? { clientDataJSON: b64url(r.clientDataJSON), authenticatorData: b64url(r.authenticatorData), transports: [...r.transports], ...(r.publicKey && { publicKey: b64url(r.publicKey) }), publicKeyAlgorithm: r.publicKeyAlgorithm, attestationObject: b64url(r.attestationObject) }
      : { clientDataJSON: b64url(r.clientDataJSON), authenticatorData: b64url(r.authenticatorData), signature: b64url(r.signature), ...(r.userHandle && { userHandle: b64url(r.userHandle) }) };
    return { id, rawId: b64url(rawId), response: json, authenticatorAttachment, clientExtensionResults: this.getClientExtensionResults(), type };
  }
  static async isConditionalMediationAvailable() { return false; }
  static async isUserVerifyingPlatformAuthenticatorAvailable() { return false; }
  // 名前の順に並べる
  static async getClientCapabilities() {
    return { conditionalCreate: false, conditionalGet: false, 'extension:credProps': true, hybridTransport: true, passkeyPlatformAuthenticator: true, relatedOrigins: false, signalAllAcceptedCredentials: false, signalCurrentUserDetails: false, signalUnknownCredential: false, userVerifyingPlatformAuthenticator: false };
  }
  static parseCreationOptionsFromJSON(options) { return fromJSON.creation(options); }
  static parseRequestOptionsFromJSON(options) { return fromJSON.request(options); }
}

const REASONS = {
  NotAllowedError: 'The operation either timed out or was not allowed. See: https://www.w3.org/TR/webauthn-2/#sctn-privacy-considerations-client.',
  InvalidStateError: 'The user attempted to register an authenticator that contains one of the credentials already registered with the relying party.',
  NotSupportedError: 'None of the algorithms specified in `pubKeyCredParams` are supported by this device.',
};
const VERIFICATION = { __proto__: null, discouraged: 0, required: 2 }; // ほかは preferred
const MIN_TIMEOUT = 300000, MAX_TIMEOUT = 600000; // ms
const startTimer = setTimeout, stopTimer = clearTimeout; // ページが差し替える前のもの
let asking = null; // 答えを待っている要求 { id, settle }
let askings = 0;
N.setCredentialHook((id, error, ...parts) => {
  if (asking === null || asking.id !== id) return;
  const { settle } = asking;
  if (error) settle(false, dom(REASONS[error], error));
  else settle(true, parts.map((part) => part instanceof Uint8Array ? sameBuf(part) : part));
});
// 始めて、答えを待つ
function askCredential(signal, timeout, ...request) {
  if (asking !== null) throw dom('A request is already pending.', 'NotAllowedError');
  const id = ++askings;
  return new Promise((resolve, reject) => {
    let timer;
    const settle = (ok, value) => {
      asking = null;
      stopTimer(timer);
      if (signal) removeAbortAlg(signal, abort);
      (ok ? resolve : reject)(value);
    };
    const stop = (reason) => { N.credentialAbort(id); settle(false, reason); };
    const abort = () => stop(signal[kReason]);
    asking = { id, settle };
    try { N.credentialStart(id, ...request); } catch (e) { settle(false, e); return; }
    timer = startTimer(() => stop(dom(REASONS.NotAllowedError, 'NotAllowedError')), Math.min(Math.max(timeout ?? MIN_TIMEOUT, MIN_TIMEOUT), MAX_TIMEOUT));
    if (signal) addAbortAlg(signal, abort);
  });
}
const made = (rawId, response, extensions) => new PublicKeyCredential(tok, { id: b64url(rawId), type: 'public-key', rawId, response, authenticatorAttachment: 'cross-platform', [kExtensions]: extensions });
const idsOf = (list) => list.filter((item) => item.type === 'public-key').map((item) => item.id);

async function createPublicKey(options, signal) {
  const { rp, user, challenge, pubKeyCredParams: params, authenticatorSelection: selection = {}, extensions = {} } = options;
  if (user.id.length < 1 || user.id.length > 64) throw new TypeError("The length of options.publicKey.user.id must be between 1 and 64 bytes.");
  const algorithms = params.length ? params.filter((param) => param.type === 'public-key').map((param) => param.alg) : [-7, -257];
  if (!algorithms.length) throw dom('None of the types specified in `pubKeyCredParams` are supported.', 'NotSupportedError');
  const wanted = ['discouraged', 'preferred', 'required'].includes(selection.residentKey) ? selection.residentKey : selection.requireResidentKey ? 'required' : 'discouraged';
  const discoverable = wanted !== 'discouraged';
  // 使えるのは、ほかの機器だけ
  if (selection.authenticatorAttachment === 'platform') throw dom(REASONS.NotAllowedError, 'NotAllowedError');
  const [clientDataJSON, rawId, authenticatorData, attestationObject, publicKey, publicKeyAlgorithm] = await askCredential(
    signal, options.timeout, rp.id, challenge, VERIFICATION[selection.userVerification] ?? 1, idsOf(options.excludeCredentials),
    rp.name, user.id, user.name, user.displayName, algorithms, discoverable, ['indirect', 'direct', 'enterprise'].includes(options.attestation));
  const response = new AuthenticatorAttestationResponse(tok, { clientDataJSON, attestationObject, authenticatorData, publicKey, publicKeyAlgorithm, transports: ['hybrid', 'internal'] });
  return made(rawId, response, extensions.credProps ? { credProps: { rk: discoverable } } : {});
}
async function getPublicKey(options, signal) {
  const allowed = idsOf(options.allowCredentials);
  // 知らない種類だけなら、何でもよいという意味にはしない
  if (!allowed.length && options.allowCredentials.length) throw dom(REASONS.NotAllowedError, 'NotAllowedError');
  const [clientDataJSON, rawId, authenticatorData, signature, userHandle] = await askCredential(
    signal, options.timeout, options.rpId, options.challenge, VERIFICATION[options.userVerification] ?? 1, allowed);
  return made(rawId, new AuthenticatorAssertionResponse(tok, { clientDataJSON, authenticatorData, signature, userHandle }), {});
}
// get と create に共通の確認
function checkCredentialOptions(options) {
  if (options.signal?.[kAb]) throw options.signal[kReason];
  if (!options.publicKey) throw dom('The requested credential type is not supported.', 'NotSupportedError');
  if (options.mediation === 'conditional') throw new TypeError('Conditional mediation is not supported.');
}
class CredentialsContainer {
  constructor(t) { if (t !== tok) illegal(); }
  async get(options = undefined) {
    options = requestOptions(options);
    checkCredentialOptions(options);
    return options.mediation === 'silent' ? null : getPublicKey(options.publicKey, options.signal);
  }
  async create(options = undefined) {
    options = creationOptions(options);
    checkCredentialOptions(options);
    return createPublicKey(options.publicKey, options.signal);
  }
  async store(credential) {
    if (!(credential instanceof Credential)) throw new TypeError("Failed to execute 'store' on 'CredentialsContainer': parameter 1 is not of type 'Credential'.");
    throw dom('Store operation not permitted for this credential type.', 'NotSupportedError');
  }
  async preventSilentAccess() {}
}
// [SecureContext]
function exposeCredentials() {
  if ('credentials' in Navigator.prototype || !N.hasCredentials()) return;
  const container = new CredentialsContainer(tok);
  for (const [name, type] of Object.entries({ Credential, CredentialsContainer, PublicKeyCredential, AuthenticatorResponse, AuthenticatorAttestationResponse, AuthenticatorAssertionResponse })) {
    Object.defineProperty(type.prototype, Symbol.toStringTag, { value: name, configurable: true });
    for (const target of [type, type.prototype]) for (const key of Object.getOwnPropertyNames(target)) {
      if (!['constructor', 'prototype', 'length', 'name'].includes(key)) Object.defineProperty(target, key, { enumerable: true });
    }
    defG(name, type);
  }
  Object.defineProperty(Navigator.prototype, 'credentials', { get() { return container; }, enumerable: true, configurable: true });
}

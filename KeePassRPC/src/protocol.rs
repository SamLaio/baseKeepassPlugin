use aes::Aes256;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use base64::prelude::*;
use crypto_bigint::{U256, U512, U1024, const_monty_params, modular::ConstMontyForm};
use serde_json::{Value, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::{ZeroizeOnDrop, Zeroizing};

// KeePassRPC 2.1 的既有 SRP 參數及封包格式僅用於與 Kee 互通。
const VERSION: u32 = 0x020100;
const FEATURES: &[&str] = &[
    "KPRPC_FEATURE_VERSION_1_6",
    "KPRPC_GENERAL_CLIENTS",
    "KPRPC_FEATURE_KEE_BRAND",
    "KPRPC_FIELD_DEFAULT_NAME_AND_ID_EMPTY",
    "KPRPC_SECURITY_FIX_20200729",
    "KPRPC_FEATURE_DTO_V2",
    "KPRPC_FEATURE_DTO_V2_R2",
];

const_monty_params!(
    Modulus,
    U512,
    "d4c7f8a2b32c11b8fba9581ec4ba4f1b04215642ef7355e37c0fc0443ef756ea2c6b8eeb755a1c723027663caa265ef785b8ff6a9b35227a52d86633dbdfca43"
);
type ModN = ConstMontyForm<Modulus, { U512::LIMBS }>;

#[derive(ZeroizeOnDrop)]
pub(crate) struct Pairing {
    expected: String,
    proof: String,
    key: [u8; 32],
}

#[derive(ZeroizeOnDrop)]
pub(crate) struct Session(pub(crate) [u8; 32]);

pub(crate) fn no_key() -> Value {
    // Kee 以這段固定的英文前綴辨識過期的瀏覽器配對紀錄。
    json!({"protocol":"setup", "version":VERSION,
        "error":{"code":"AUTH_FAILED", "messageParams":["Stored key not found"]}})
}

fn setup(request: &Value, stage: &str) -> Option<()> {
    (request["protocol"] == "setup"
        && request["key"].is_null()
        && request["srp"]["stage"] == stage
        && matches!(request["srp"]["securityLevel"].as_u64(), Some(2 | 3)))
    .then_some(())
}

fn compatible(request: &Value) -> Option<()> {
    let features = request["features"].as_array()?;
    [
        "KPRPC_FEATURE_VERSION_1_6",
        "KPRPC_FEATURE_WARN_USER_WHEN_FEATURE_MISSING",
    ]
    .iter()
    .all(|required| features.iter().any(|feature| feature == required))
    .then_some(())
}

// 沿用 KeyChallengeResponse.cs 與 Kee 的 keyChallengeResponse1/2 格式。
pub(crate) struct Challenge {
    nonce: String,
    level: u64,
}

impl Challenge {
    pub(crate) fn begin(hello: &Value, identity: &str, minimum: u64) -> Option<(Self, Value)> {
        compatible(hello)?;
        let level = hello["key"]["securityLevel"].as_u64()?;
        if hello["protocol"] != "setup"
            || !hello["srp"].is_null()
            || hello["key"]["username"] != identity
            || !matches!(level, 2 | 3)
            || level < minimum
            || !hello["encryptionNotRequired"].is_null()
        {
            return None;
        }
        let nonce = U256::from_be_slice(&rand::random::<[u8; 32]>()).to_string_radix_vartime(10);
        let message = json!({"protocol":"setup","version":VERSION,"features":FEATURES,
            "key":{"securityLevel":3,"sc":nonce}});
        Some((Self { nonce, level }, message))
    }

    pub(crate) fn finish(self, proof: &Value, session: &Session) -> Option<Value> {
        let cc = proof["key"]["cc"].as_str()?;
        let cr = proof["key"]["cr"].as_str()?;
        if proof["protocol"] != "setup"
            || !proof["srp"].is_null()
            || proof["key"]["securityLevel"] != self.level
            || !proof["encryptionNotRequired"].is_null()
            || !(1..=64).contains(&cc.len())
            || !cc.bytes().all(|c| c.is_ascii_hexdigit())
            || cr.len() != 64
        {
            return None;
        }
        let key = Zeroizing::new(format!("{:x}", U256::from_be_slice(&session.0)));
        let digest = |prefix: &str| {
            let hash = Sha256::new()
                .chain_update(prefix)
                .chain_update(key.as_bytes())
                .chain_update(&self.nonce)
                .chain_update(cc)
                .finalize();
            Zeroizing::new(format!("{:x}", U256::from_be_slice(&hash)))
        };
        if !bool::from(digest("1").as_bytes().ct_eq(cr.as_bytes())) {
            return None;
        }
        Some(
            json!({"protocol":"setup","version":VERSION,"key":{"securityLevel":3,"sr":digest("0").as_str()}}),
        )
    }
}

impl Pairing {
    pub(crate) fn begin(request: &Value, code: &str) -> Option<(Self, Value)> {
        setup(request, "identifyToServer")?;
        compatible(request)?;
        let identity = request["srp"]["I"].as_str()?;
        let public = request["srp"]["A"].as_str()?;
        if code.is_empty()
            || !(1..=256).contains(&identity.len())
            || !(1..=128).contains(&public.len())
            || !public.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let a = U512::from_str_radix_vartime(public, 16).ok()?;
        if a == U512::ZERO || a >= ModN::MODULUS.get() {
            return None;
        }

        let salt = U256::from_be_slice(&rand::random::<[u8; 32]>()).to_string_radix_vartime(10);
        let x = Zeroizing::new(U256::from_be_slice(
            &Sha256::new()
                .chain_update(&salt)
                .chain_update(code)
                .finalize(),
        ));
        let g = ModN::new(&U512::from(2u8));
        let verifier = Zeroizing::new(g.pow(&x));
        let b = Zeroizing::new(U256::from_be_slice(&rand::random::<[u8; 32]>()));
        if *b == U256::ZERO {
            return None;
        }
        // 線上傳送的 B 保留完整精度，只有群運算使用模數。
        let k =
            U512::from_str_radix_vartime("b7867f1299da8cc24ab93e08986ebc4d6a478ad0", 16).ok()?;
        let kv: U1024 = k.concatenating_mul(&verifier.retrieve());
        let big_b = kv.wrapping_add(&g.pow(&b).retrieve().resize());
        if big_b
            % ModN::MODULUS
                .get()
                .resize::<{ U1024::LIMBS }>()
                .to_nz()
                .unwrap()
            == U1024::ZERO
        {
            return None;
        }
        let b_hex = big_b.to_string_radix_vartime(16).to_ascii_uppercase();
        let u = U256::from_be_slice(
            &Sha256::new()
                .chain_update(public)
                .chain_update(&b_hex)
                .finalize(),
        );
        if u == U256::ZERO {
            return None;
        }

        let shared = Zeroizing::new((ModN::new(&a) * verifier.pow(&u)).pow(&b).retrieve());
        let hex = Zeroizing::new(format!("{:X}", *shared));
        let secret = hex.trim_start_matches('0');
        if secret.is_empty() {
            return None;
        }
        let a_hex = a.to_string_radix_vartime(16).to_ascii_uppercase();
        let proof_hash = |middle: &str| {
            U256::from_be_slice(
                &Sha256::new()
                    .chain_update(&a_hex)
                    .chain_update(middle)
                    .chain_update(secret)
                    .finalize(),
            )
        };
        let expected = format!("{:x}", proof_hash(&b_hex));
        let proof = format!("{:X}", proof_hash(&expected));
        let pairing = Self {
            expected,
            proof,
            key: Sha256::digest(secret).into(),
        };
        let reply = json!({"protocol":"setup","version":VERSION,"features":FEATURES,
            "srp":{"stage":"identifyToClient", "securityLevel":3, "s":salt, "B":b_hex}});
        Some((pairing, reply))
    }

    pub(crate) fn finish(self, request: &Value) -> Option<(Session, Value)> {
        setup(request, "proofToServer")?;
        let m = request["srp"]["M"].as_str()?;
        if m.len() != 64
            || !bool::from(
                self.expected
                    .as_bytes()
                    .ct_eq(m.to_ascii_lowercase().as_bytes()),
            )
        {
            return None;
        }
        Some((
            Session(self.key),
            json!({"protocol":"setup","version":VERSION,
            "srp":{"stage":"proofToClient","securityLevel":3,"M2":self.proof}}),
        ))
    }
}

impl Session {
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self([0x07; 32])
    }
    // 原版欄位名稱為 hmac，實際計算順序依 Kee 的 kprpcClient.ts。
    fn tag(&self, ciphertext: &[u8], iv: &[u8]) -> [u8; 20] {
        Sha1::new()
            .chain_update(Sha1::digest(self.0))
            .chain_update(ciphertext)
            .chain_update(iv)
            .finalize()
            .into()
    }

    pub(crate) fn encrypt(&self, response: &Value) -> Option<Value> {
        let iv = rand::random::<[u8; 16]>();
        let plaintext = Zeroizing::new(serde_json::to_vec(response).ok()?);
        let ciphertext = cbc::Encryptor::<Aes256>::new((&self.0).into(), (&iv).into())
            .encrypt_padded_vec::<Pkcs7>(&plaintext);
        Some(json!({"protocol":"jsonrpc", "version":VERSION, "jsonrpc":{
            "message":BASE64_STANDARD.encode(&ciphertext),
            "iv":BASE64_STANDARD.encode(iv),
            "hmac":BASE64_STANDARD.encode(self.tag(&ciphertext,&iv))}}))
    }

    pub(crate) fn decrypt(&self, envelope: &Value) -> Option<Value> {
        if envelope["protocol"] != "jsonrpc" || !envelope["encryptionNotRequired"].is_null() {
            return None;
        }
        let container = &envelope["jsonrpc"];
        let decode = |name: &str, max: usize| {
            let text = container[name].as_str()?;
            if text.len() > max {
                return None;
            }
            BASE64_STANDARD.decode(text).ok()
        };
        let iv: [u8; 16] = decode("iv", 24)?.try_into().ok()?;
        let tag: [u8; 20] = decode("hmac", 28)?.try_into().ok()?;
        let mut bytes = Zeroizing::new(decode("message", 1024 * 1024)?);
        if !bool::from(self.tag(&bytes, &iv).ct_eq(&tag)) {
            return None;
        }
        let plaintext = cbc::Decryptor::<Aes256>::new((&self.0).into(), (&iv).into())
            .decrypt_padded::<Pkcs7>(&mut bytes)
            .ok()?;
        serde_json::from_slice(plaintext).ok()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn identify() -> Value {
        json!({"protocol":"setup","version":131072, "features":["KPRPC_FEATURE_VERSION_1_6","KPRPC_FEATURE_WARN_USER_WHEN_FEATURE_MISSING","KPRPC_FEATURE_DTO_V2"],
            "srp":{"stage":"identifyToServer","securityLevel":2,"I":"test-client","A":"20"}})
    }

    // 對應 identify 的測試用戶端，固定 a = 5、A = 0x20，只使用測試配對碼。
    pub(crate) fn client_proof(reply: &Value, code: &str) -> (Value, Session) {
        let srp = &reply["srp"];
        let salt = srp["s"].as_str().unwrap();
        let public = srp["B"].as_str().unwrap();
        let hash = |s: String| U256::from_be_slice(&Sha256::digest(s));
        let x = hash(format!("{salt}{code}"));
        let u = hash(format!("20{public}"));
        let k =
            U512::from_str_radix_vartime("b7867f1299da8cc24ab93e08986ebc4d6a478ad0", 16).unwrap();
        let b = U1024::from_str_radix_vartime(public, 16).unwrap();
        let base = ModN::new(&b.rem_vartime(ModN::MODULUS.as_nz_ref()))
            - ModN::new(&k) * ModN::new(&U512::from(2u8)).pow(&x);
        let ux: U512 = u.concatenating_mul(&x);
        let shared = base.pow(&(ux + U512::from(5u8))).retrieve();
        let secret = shared.to_string_radix_vartime(16).to_ascii_uppercase();
        let proof = format!("{:x}", hash(format!("20{public}{secret}")));
        (
            json!({"protocol":"setup","srp":{"stage":"proofToServer","securityLevel":2,"M":proof}}),
            Session(Sha256::digest(secret).into()),
        )
    }

    #[test]
    fn requires_valid_identification_and_proof() {
        let mut request = identify();
        for a in [
            "",
            "0",
            "-1",
            "a ",
            &"a".repeat(129),
            &format!("{:X}", ModN::MODULUS),
        ] {
            request["srp"]["A"] = json!(a);
            assert!(Pairing::begin(&request, "test-code").is_none());
        }
        let mut request = identify();
        request["srp"]["securityLevel"] = json!(1);
        assert!(Pairing::begin(&request, "test-code").is_none());
        let (pairing, reply) = Pairing::begin(&identify(), "test-code").unwrap();
        assert_eq!(reply["srp"]["stage"], "identifyToClient");
        assert_eq!(pairing.expected.len(), 64);
        assert!(pairing.finish(&json!({"protocol":"setup","srp":{"stage":"proofToServer","securityLevel":2,"M":"0".repeat(64)}})).is_none());
        assert_eq!(no_key()["error"]["code"], "AUTH_FAILED");
    }

    #[test]
    fn reconnect_needs_same_identity_level_and_fresh_proof() {
        let mut hello = identify();
        hello["srp"] = Value::Null;
        hello["key"] = json!({"username":"test-client", "securityLevel":2});
        assert!(Challenge::begin(&hello, "different", 2).is_none());
        assert!(Challenge::begin(&hello, "test-client", 3).is_none());
        let (challenge, message) = Challenge::begin(&hello, "test-client", 2).unwrap();
        let sc = message["key"]["sc"].as_str().unwrap();
        let cc = "ab".repeat(32);
        let digest = |prefix: &str| {
            let input = format!("{}{}{}{}", prefix, "07".repeat(32), sc, cc);
            Sha256::digest(input)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let proof = json!({"protocol":"setup","key":{"securityLevel":2,"cc":cc,"cr":digest("1")}});
        let session = Session::fixture();
        let reply = challenge.finish(&proof, &session).unwrap();
        assert_eq!(reply["key"]["sr"], digest("0"));
        let (next, _) = Challenge::begin(&hello, "test-client", 2).unwrap();
        assert!(next.finish(&proof, &session).is_none());
    }

    #[test]
    fn authenticates_before_decrypting() {
        let session = Session([7; 32]);
        let data = json!({"id":1,"result":"僅供測試"});
        let packet = session.encrypt(&data).unwrap();
        assert!(session.decrypt(&packet) == Some(data));
        assert!(Session([6; 32]).decrypt(&packet).is_none());
        for field in ["message", "hmac", "iv"] {
            let mut modified = packet.clone();
            let mut bytes = BASE64_STANDARD
                .decode(packet["jsonrpc"][field].as_str().unwrap())
                .unwrap();
            bytes[0] ^= 1;
            modified["jsonrpc"][field] = json!(BASE64_STANDARD.encode(bytes));
            assert!(session.decrypt(&modified).is_none());
        }
        let mut modified = packet;
        modified["encryptionNotRequired"] = json!(true);
        assert!(session.decrypt(&modified).is_none());
    }
}

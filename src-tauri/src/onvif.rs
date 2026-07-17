//! ONVIF (Profile S) support: WS-Discovery to find cameras on the LAN, and
//! SOAP device/media calls to resolve a camera's RTSP stream URI. ONVIF does
//! not replace RTSP — it's a discovery/control layer whose end result
//! (`GetStreamUri`) is an `rtsp://...` URL, which callers feed into the
//! existing `Settings.rtsp_url` / ffmpeg pipeline unchanged.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use base64::Engine as _;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use serde::Serialize;
use sha1::{Digest, Sha1};
use uuid::Uuid;

const WS_DISCOVERY_MULTICAST_ADDR: &str = "239.255.255.250:3702";

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DiscoveredCamera {
    pub xaddr: String,
    pub scopes: Vec<String>,
    pub name: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OnvifProfile {
    pub token: String,
    pub name: String,
}

pub struct OnvifCredentials<'a> {
    pub username: &'a str,
    pub password: &'a str,
}

/// Strips a namespace prefix (e.g. `"d:Probe"` -> `"Probe"`) so parsing
/// doesn't depend on which prefix a given camera vendor happens to use.
fn local_name(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

fn xml_name(e: &quick_xml::events::BytesStart<'_>) -> String {
    String::from_utf8_lossy(e.name().as_ref()).into_owned()
}

fn xml_end_name(e: &quick_xml::events::BytesEnd<'_>) -> String {
    String::from_utf8_lossy(e.name().as_ref()).into_owned()
}

// --- WS-Discovery (UDP multicast) ---

pub fn build_probe_message(message_id: &str) -> String {
    format!(
        r#"<e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>urn:uuid:{message_id}</w:MessageID><w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#
    )
}

fn friendly_name_from_scopes(scopes: &[String]) -> Option<String> {
    scopes.iter().find_map(|s| {
        s.strip_prefix("onvif://www.onvif.org/name/")
            .map(|n| n.replace('_', " "))
    })
}

/// Parses zero or more `d:ProbeMatch` entries out of a WS-Discovery response
/// datagram. Skips any entry missing an XAddr rather than failing the whole
/// batch, since a single malformed reply shouldn't abort a scan.
pub fn parse_probe_matches(xml: &str) -> Result<Vec<DiscoveredCamera>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut cameras = Vec::new();
    let mut buf = Vec::new();

    let mut in_match = false;
    let mut current_field: Option<&'static str> = None;
    let mut xaddrs_text = String::new();
    let mut scopes_text = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name(&xml_name(&e)).to_string();
                if local == "ProbeMatch" {
                    in_match = true;
                    xaddrs_text.clear();
                    scopes_text.clear();
                } else if in_match && local == "XAddrs" {
                    current_field = Some("XAddrs");
                } else if in_match && local == "Scopes" {
                    current_field = Some("Scopes");
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(field) = current_field {
                    let text = t.unescape().unwrap_or_default().into_owned();
                    match field {
                        "XAddrs" => xaddrs_text.push_str(&text),
                        "Scopes" => scopes_text.push_str(&text),
                        _ => {}
                    }
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(&xml_end_name(&e)).to_string();
                if local == "XAddrs" || local == "Scopes" {
                    current_field = None;
                } else if local == "ProbeMatch" {
                    in_match = false;
                    if let Some(xaddr) = xaddrs_text.split_whitespace().next() {
                        let scopes: Vec<String> =
                            scopes_text.split_whitespace().map(str::to_string).collect();
                        let name = friendly_name_from_scopes(&scopes);
                        cameras.push(DiscoveredCamera {
                            xaddr: xaddr.to_string(),
                            scopes,
                            name,
                        });
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML parse error: {e}")),
            _ => {}
        }
        buf.clear();
    }

    Ok(cameras)
}

/// Real (non-loopback, non-link-local) local IPv4 addresses to send the
/// probe from. WS-Discovery relies on the OS picking the right outbound
/// interface for a multicast send, but on a machine with VPN/Docker/WSL/
/// Hyper-V virtual adapters present, the interface with the lowest routing
/// metric is often one of those — sometimes a disconnected adapter stuck on
/// an APIPA (169.254.0.0/16) address — rather than the real LAN NIC, so the
/// probe silently goes nowhere. Sending explicitly from every real interface
/// sidesteps that guesswork entirely.
fn candidate_source_ips() -> Vec<Ipv4Addr> {
    let interfaces = match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces,
        Err(e) => {
            tracing::debug!("Failed to enumerate network interfaces: {e}");
            return Vec::new();
        }
    };

    interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback())
        .filter_map(|iface| match iface.ip() {
            IpAddr::V4(ip) if !ip.is_link_local() => Some(ip),
            _ => None,
        })
        .collect()
}

fn bind_multicast_socket(local_ip: Ipv4Addr) -> std::io::Result<tokio::net::UdpSocket> {
    use socket2::{Domain, Socket, Type};

    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::new(IpAddr::V4(local_ip), 0).into())?;
    socket.set_multicast_if_v4(&local_ip)?;
    socket.set_nonblocking(true)?;
    tokio::net::UdpSocket::from_std(socket.into())
}

/// Sends a WS-Discovery Probe from `socket` and collects ProbeMatch replies
/// (unicast back to our ephemeral port — no multicast group join needed)
/// until `deadline`.
///
/// Checks the deadline per-iteration (rather than wrapping this whole
/// function in an outer `tokio::time::timeout`) so that when time runs out,
/// whatever was already collected is returned normally. An outer timeout
/// would instead cancel and drop this future on expiry, discarding the
/// `cameras` vector built up inside it — since the internal recv loop never
/// exits on its own (a camera can keep replying, or simply not exist),
/// *every* call would hit that timeout and silently lose all results.
async fn probe_and_collect(
    socket: tokio::net::UdpSocket,
    probe: &str,
    deadline: Instant,
) -> Vec<DiscoveredCamera> {
    if let Err(e) = socket
        .send_to(probe.as_bytes(), WS_DISCOVERY_MULTICAST_ADDR)
        .await
    {
        tracing::debug!("Failed to send WS-Discovery probe: {e}");
        return Vec::new();
    }

    let mut cameras = Vec::new();
    let mut buf = vec![0u8; 65536];

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, _addr))) => {
                let text = String::from_utf8_lossy(&buf[..len]);
                match parse_probe_matches(&text) {
                    Ok(matches) => cameras.extend(matches),
                    Err(e) => tracing::debug!("Skipping malformed WS-Discovery response: {e}"),
                }
            }
            Ok(Err(e)) => {
                tracing::debug!("WS-Discovery recv error: {e}");
                break;
            }
            Err(_) => break, // deadline reached
        }
    }

    cameras
}

/// Probes for ONVIF cameras on the LAN, sending from every real local
/// interface (see [`candidate_source_ips`]) to avoid depending on the OS
/// picking the right one, and collecting replies for `timeout`.
pub async fn discover(timeout: Duration) -> Result<Vec<DiscoveredCamera>, String> {
    let mut source_ips = candidate_source_ips();
    if source_ips.is_empty() {
        // No usable interface list (enumeration failed) — fall back to
        // letting the OS pick, same as the original single-socket behavior.
        source_ips.push(Ipv4Addr::UNSPECIFIED);
    }

    let message_id = Uuid::new_v4().to_string();
    let probe = build_probe_message(&message_id);
    let deadline = Instant::now() + timeout;

    let mut join_set = tokio::task::JoinSet::new();
    for ip in source_ips {
        let probe = probe.clone();
        join_set.spawn(async move {
            let socket = if ip.is_unspecified() {
                tokio::net::UdpSocket::bind("0.0.0.0:0").await
            } else {
                bind_multicast_socket(ip)
            };
            match socket {
                Ok(socket) => probe_and_collect(socket, &probe, deadline).await,
                Err(e) => {
                    tracing::debug!("Failed to bind WS-Discovery socket on {ip}: {e}");
                    Vec::new()
                }
            }
        });
    }

    let mut cameras = Vec::new();
    let mut seen_xaddrs = HashSet::new();
    while let Some(result) = join_set.join_next().await {
        for camera in result.unwrap_or_default() {
            if seen_xaddrs.insert(camera.xaddr.clone()) {
                cameras.push(camera);
            }
        }
    }

    Ok(cameras)
}

// --- SOAP plumbing ---

fn digest_password(password: &str, nonce: &[u8], created: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(nonce);
    hasher.update(created.as_bytes());
    hasher.update(password.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
}

fn current_iso8601() -> String {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn ws_security_header(creds: &OnvifCredentials<'_>) -> String {
    let nonce_bytes = *Uuid::new_v4().as_bytes();
    let nonce_b64 = base64::engine::general_purpose::STANDARD.encode(nonce_bytes);
    let created = current_iso8601();
    let digest = digest_password(creds.password, &nonce_bytes, &created);
    // Type/EncodingType below must match the OASIS constants byte-for-byte
    // ("wss-username-token-profile-1.0" / "wss-soap-message-security-1.0",
    // *not* "wss-wssecurity-username-token-profile-1.0" /
    // "wss-wssecurity-soap-message-security-1.0"). Some WCF-based ONVIF
    // stacks string-match these rather than treating them as opaque URIs; if
    // they don't match exactly, the device silently treats the digest as
    // plain text (fails to match) and rejects with a generic NotAuthorized
    // fault, even though the SHA1 digest computation itself is correct.
    format!(
        r#"<wsse:Security xmlns:wsse="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><wsse:UsernameToken><wsse:Username>{username}</wsse:Username><wsse:Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</wsse:Password><wsse:Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{nonce_b64}</wsse:Nonce><wsu:Created>{created}</wsu:Created></wsse:UsernameToken></wsse:Security>"#,
        username = creds.username,
    )
}

fn soap_envelope(body_xml: &str, creds: &OnvifCredentials<'_>) -> String {
    let security = ws_security_header(creds);
    format!(
        r#"<soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope"><soap:Header>{security}</soap:Header><soap:Body>{body_xml}</soap:Body></soap:Envelope>"#
    )
}

fn get_capabilities_body() -> &'static str {
    r#"<GetCapabilities xmlns="http://www.onvif.org/ver10/device/wsdl"><Category>Media</Category></GetCapabilities>"#
}

fn get_profiles_body() -> &'static str {
    r#"<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#
}

fn get_stream_uri_body(profile_token: &str) -> String {
    format!(
        r#"<GetStreamUri xmlns="http://www.onvif.org/ver10/media/wsdl"><StreamSetup><Stream xmlns="http://www.onvif.org/ver10/schema">RTP-Unicast</Stream><Transport xmlns="http://www.onvif.org/ver10/schema"><Protocol>RTSP</Protocol></Transport></StreamSetup><ProfileToken>{profile_token}</ProfileToken></GetStreamUri>"#
    )
}

/// Extracts a human-readable reason from a SOAP 1.2 `env:Fault` body, if the
/// response is one. Returns `None` for a normal (non-fault) response.
fn parse_soap_fault(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut found_fault = false;
    let mut in_text = false;
    let mut reason = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name(&xml_name(&e)).to_string();
                if local == "Fault" {
                    found_fault = true;
                } else if found_fault && (local == "Text" || local == "faultstring") {
                    in_text = true;
                }
            }
            Ok(Event::Text(t)) => {
                if in_text {
                    reason.push_str(&t.unescape().unwrap_or_default());
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(&xml_end_name(&e)).to_string();
                if local == "Text" || local == "faultstring" {
                    in_text = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if !found_fault {
        return None;
    }
    Some(if reason.is_empty() {
        "Device returned a SOAP fault".to_string()
    } else {
        reason
    })
}

fn parse_media_xaddr(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_media = false;
    let mut in_xaddr = false;
    let mut xaddr = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name(&xml_name(&e)).to_string();
                if local == "Media" {
                    in_media = true;
                } else if in_media && local == "XAddr" {
                    in_xaddr = true;
                }
            }
            Ok(Event::Text(t)) => {
                if in_xaddr {
                    xaddr.push_str(&t.unescape().unwrap_or_default());
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(&xml_end_name(&e)).to_string();
                if local == "XAddr" {
                    in_xaddr = false;
                } else if local == "Media" {
                    if !xaddr.is_empty() {
                        break;
                    }
                    in_media = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    if xaddr.is_empty() {
        None
    } else {
        Some(xaddr)
    }
}

fn parse_profiles(xml: &str) -> Result<Vec<OnvifProfile>, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut profiles = Vec::new();
    let mut current_token: Option<String> = None;
    // Depth relative to the current Profiles element (0 = direct child level).
    // A profile has several *nested* sub-configs (VideoSourceConfiguration,
    // AudioEncoderConfiguration, PTZConfiguration, ...) that each carry their
    // own <tt:Name>, so only a Name at depth 0 is the profile's own name —
    // anything deeper must be ignored or profile names come out as every
    // nested Name concatenated together.
    let mut depth: u32 = 0;
    let mut in_name = false;
    let mut name_captured = false;
    let mut current_name = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = local_name(&xml_name(&e)).to_string();
                if current_token.is_none() && local == "Profiles" {
                    current_token = e.attributes().flatten().find_map(|a| {
                        if local_name(&String::from_utf8_lossy(a.key.as_ref())) == "token" {
                            Some(String::from_utf8_lossy(&a.value).into_owned())
                        } else {
                            None
                        }
                    });
                    depth = 0;
                    name_captured = false;
                    current_name.clear();
                } else if current_token.is_some() {
                    if depth == 0 && local == "Name" && !name_captured {
                        in_name = true;
                    }
                    depth += 1;
                }
            }
            Ok(Event::Text(t)) => {
                if in_name {
                    current_name.push_str(&t.unescape().unwrap_or_default());
                }
            }
            Ok(Event::End(e)) => {
                let local = local_name(&xml_end_name(&e)).to_string();
                if current_token.is_some() {
                    if local == "Name" && in_name {
                        in_name = false;
                        name_captured = true;
                    }
                    if local == "Profiles" {
                        if let Some(token) = current_token.take() {
                            let name = if current_name.is_empty() {
                                "Profile".to_string()
                            } else {
                                current_name.clone()
                            };
                            profiles.push(OnvifProfile { token, name });
                        }
                    } else {
                        depth = depth.saturating_sub(1);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML parse error: {e}")),
            _ => {}
        }
        buf.clear();
    }

    Ok(profiles)
}

fn parse_stream_uri(xml: &str) -> Result<String, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_uri = false;
    let mut uri = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if local_name(&xml_name(&e)) == "Uri" {
                    in_uri = true;
                }
            }
            Ok(Event::Text(t)) => {
                if in_uri {
                    uri.push_str(&t.unescape().unwrap_or_default());
                }
            }
            Ok(Event::End(e)) => {
                if local_name(&xml_end_name(&e)) == "Uri" {
                    if !uri.is_empty() {
                        break;
                    }
                    in_uri = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("XML parse error: {e}")),
            _ => {}
        }
        buf.clear();
    }

    if uri.is_empty() {
        Err("Device response did not include a stream URI".to_string())
    } else {
        Ok(uri)
    }
}

async fn soap_post(
    client: &reqwest::Client,
    url: &str,
    action: &str,
    envelope: String,
) -> Result<String, String> {
    let resp = client
        .post(url)
        .header("Content-Type", "application/soap+xml; charset=utf-8")
        .header("SOAPAction", action)
        .body(envelope)
        .send()
        .await
        .map_err(|e| format!("Could not reach device at {url}: {e}"))?;

    let status = resp.status();
    let body = resp.text().await.map_err(|e| e.to_string())?;

    if let Some(fault) = parse_soap_fault(&body) {
        return Err(fault);
    }
    if !status.is_success() {
        return Err(format!("Device returned HTTP {status}"));
    }
    Ok(body)
}

// --- Public device/media API ---

/// Best-effort device service address when a camera wasn't found via
/// discovery (different subnet/VLAN) and the user enters it manually.
pub fn manual_xaddr(host: &str, port: u16) -> String {
    format!("http://{host}:{port}/onvif/device_service")
}

async fn get_media_xaddr(
    client: &reqwest::Client,
    device_xaddr: &str,
    creds: &OnvifCredentials<'_>,
) -> Result<String, String> {
    let body = soap_envelope(get_capabilities_body(), creds);
    let response = soap_post(
        client,
        device_xaddr,
        "http://www.onvif.org/ver10/device/wsdl/GetCapabilities",
        body,
    )
    .await?;
    parse_media_xaddr(&response)
        .ok_or_else(|| "This device doesn't appear to support ONVIF media profiles.".to_string())
}

pub async fn get_profiles(
    device_xaddr: &str,
    creds: &OnvifCredentials<'_>,
) -> Result<Vec<OnvifProfile>, String> {
    let client = reqwest::Client::new();
    let media_xaddr = get_media_xaddr(&client, device_xaddr, creds).await?;
    let body = soap_envelope(get_profiles_body(), creds);
    let response = soap_post(
        &client,
        &media_xaddr,
        "http://www.onvif.org/ver10/media/wsdl/GetProfiles",
        body,
    )
    .await?;
    parse_profiles(&response)
}

pub async fn get_stream_uri(
    device_xaddr: &str,
    creds: &OnvifCredentials<'_>,
    profile_token: &str,
) -> Result<String, String> {
    let client = reqwest::Client::new();
    let media_xaddr = get_media_xaddr(&client, device_xaddr, creds).await?;
    let body = soap_envelope(&get_stream_uri_body(profile_token), creds);
    let response = soap_post(
        &client,
        &media_xaddr,
        "http://www.onvif.org/ver10/media/wsdl/GetStreamUri",
        body,
    )
    .await?;
    parse_stream_uri(&response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_message_targets_network_video_transmitters() {
        let msg = build_probe_message("abc-123");

        assert!(msg.contains("d:Probe"));
        assert!(msg.contains("urn:uuid:abc-123"));
        assert!(msg.contains("dn:NetworkVideoTransmitter"));
    }

    #[test]
    fn manual_xaddr_formats_standard_device_service_path() {
        assert_eq!(
            manual_xaddr("192.168.1.50", 80),
            "http://192.168.1.50:80/onvif/device_service"
        );
    }

    #[test]
    fn parses_single_probe_match_with_xaddr_and_friendly_name() {
        let xml = r#"<?xml version="1.0"?>
            <e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope"
                        xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"
                        xmlns:a="http://schemas.xmlsoap.org/ws/2004/08/addressing">
              <e:Body>
                <d:ProbeMatches>
                  <d:ProbeMatch>
                    <a:EndpointReference><a:Address>urn:uuid:deadbeef</a:Address></a:EndpointReference>
                    <d:Types>dn:NetworkVideoTransmitter</d:Types>
                    <d:Scopes>onvif://www.onvif.org/name/Front_Yard_Cam onvif://www.onvif.org/hardware/IPCAM</d:Scopes>
                    <d:XAddrs>http://192.168.1.50/onvif/device_service</d:XAddrs>
                  </d:ProbeMatch>
                </d:ProbeMatches>
              </e:Body>
            </e:Envelope>"#;

        let cameras = parse_probe_matches(xml).unwrap();

        assert_eq!(cameras.len(), 1);
        assert_eq!(cameras[0].xaddr, "http://192.168.1.50/onvif/device_service");
        assert_eq!(cameras[0].name.as_deref(), Some("Front Yard Cam"));
        assert_eq!(cameras[0].scopes.len(), 2);
    }

    #[test]
    fn parse_probe_matches_returns_empty_for_no_matches() {
        let xml = r#"<e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope">
            <e:Body><d:ProbeMatches xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery"/></e:Body>
        </e:Envelope>"#;

        let cameras = parse_probe_matches(xml).unwrap();

        assert!(cameras.is_empty());
    }

    #[test]
    fn parse_probe_matches_skips_entry_missing_xaddr() {
        let xml = r#"<e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope"
                                 xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery">
            <e:Body><d:ProbeMatches>
                <d:ProbeMatch><d:Scopes>onvif://www.onvif.org/hardware/X</d:Scopes></d:ProbeMatch>
            </d:ProbeMatches></e:Body>
        </e:Envelope>"#;

        let cameras = parse_probe_matches(xml).unwrap();

        assert!(cameras.is_empty());
    }

    #[test]
    fn digest_password_matches_known_vector() {
        // Computed independently via Python: base64(sha1(nonce + created + password)).
        let nonce = [1u8, 2, 3, 4];
        let created = "2024-01-01T00:00:00Z";
        let digest = digest_password("test", &nonce, created);

        assert_eq!(digest, "f2QuzszQSiSyz4Sgr6jg0NRs5/s=");
    }

    #[test]
    fn soap_envelope_wraps_body_with_security_header() {
        let creds = OnvifCredentials {
            username: "admin",
            password: "secret",
        };
        let envelope = soap_envelope("<GetProfiles/>", &creds);

        assert!(envelope.contains("<soap:Envelope"));
        assert!(envelope.contains("<wsse:UsernameToken>"));
        assert!(envelope.contains("<wsse:Username>admin</wsse:Username>"));
        assert!(envelope.contains("<GetProfiles/>"));
        assert!(!envelope.contains("secret")); // password must never appear in plaintext
    }

    #[test]
    fn ws_security_uses_exact_oasis_type_and_encoding_uris() {
        // Regression test: some ONVIF stacks (observed on a WCF-based camera
        // during manual testing) string-match these URIs rather than
        // treating them as opaque identifiers. A near-miss like inserting
        // "wssecurity-" into the path silently breaks digest auth with a
        // generic NotAuthorized fault instead of a clear "bad URI" error.
        let creds = OnvifCredentials {
            username: "admin",
            password: "secret",
        };
        let envelope = soap_envelope("<GetProfiles/>", &creds);

        assert!(envelope.contains(
            r#"Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest""#
        ));
        assert!(envelope.contains(
            r#"EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary""#
        ));
        assert!(!envelope.contains("wss-wssecurity-username-token-profile"));
        assert!(!envelope.contains("wss-wssecurity-soap-message-security"));
    }

    #[test]
    fn get_stream_uri_body_includes_profile_token_and_rtsp_protocol() {
        let body = get_stream_uri_body("profile_1");

        assert!(body.contains("profile_1"));
        assert!(body.contains("RTSP"));
        assert!(body.contains("RTP-Unicast"));
    }

    #[test]
    fn parse_soap_fault_extracts_reason_text() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><env:Fault>
                <env:Code><env:Value>env:Sender</env:Value></env:Code>
                <env:Reason><env:Text xml:lang="en">Sender not Authorized</env:Text></env:Reason>
            </env:Fault></env:Body>
        </env:Envelope>"#;

        let fault = parse_soap_fault(xml);

        assert_eq!(fault.as_deref(), Some("Sender not Authorized"));
    }

    #[test]
    fn parse_soap_fault_returns_none_for_success_response() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><GetProfilesResponse/></env:Body>
        </env:Envelope>"#;

        assert!(parse_soap_fault(xml).is_none());
    }

    #[test]
    fn parse_media_xaddr_finds_media_service_url() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><tds:GetCapabilitiesResponse xmlns:tds="http://www.onvif.org/ver10/device/wsdl">
                <tds:Capabilities>
                    <tt:Media xmlns:tt="http://www.onvif.org/ver10/schema">
                        <tt:XAddr>http://192.168.1.50/onvif/media_service</tt:XAddr>
                    </tt:Media>
                </tds:Capabilities>
            </tds:GetCapabilitiesResponse></env:Body>
        </env:Envelope>"#;

        let xaddr = parse_media_xaddr(xml);

        assert_eq!(
            xaddr.as_deref(),
            Some("http://192.168.1.50/onvif/media_service")
        );
    }

    #[test]
    fn parse_profiles_extracts_token_and_name_for_each_profile() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><trt:GetProfilesResponse xmlns:trt="http://www.onvif.org/ver10/media/wsdl">
                <trt:Profiles token="profile_1">
                    <tt:Name xmlns:tt="http://www.onvif.org/ver10/schema">MainStream</tt:Name>
                </trt:Profiles>
                <trt:Profiles token="profile_2">
                    <tt:Name xmlns:tt="http://www.onvif.org/ver10/schema">SubStream</tt:Name>
                </trt:Profiles>
            </trt:GetProfilesResponse></env:Body>
        </env:Envelope>"#;

        let profiles = parse_profiles(xml).unwrap();

        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].token, "profile_1");
        assert_eq!(profiles[0].name, "MainStream");
        assert_eq!(profiles[1].token, "profile_2");
        assert_eq!(profiles[1].name, "SubStream");
    }

    #[test]
    fn parse_profiles_ignores_nested_names_in_sub_configs() {
        // Regression test for a real device response (observed during manual
        // testing): each Profiles element contains several nested configs
        // (VideoSourceConfiguration, AudioEncoderConfiguration, PTZConfiguration,
        // ...) that each carry their own <tt:Name>. Only the profile's own
        // direct-child Name ("mainStream") should be captured, not those too.
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><trt:GetProfilesResponse xmlns:trt="http://www.onvif.org/ver10/media/wsdl">
                <trt:Profiles fixed="true" token="profile_1">
                    <tt:Name>mainStream</tt:Name>
                    <tt:VideoSourceConfiguration token="vsconf">
                        <tt:Name>VideoSourceConfig</tt:Name>
                        <tt:UseCount>3</tt:UseCount>
                    </tt:VideoSourceConfiguration>
                    <tt:AudioEncoderConfiguration token="microphone">
                        <tt:Name>AudioEncoder_1</tt:Name>
                    </tt:AudioEncoderConfiguration>
                    <tt:PTZConfiguration token="PTZTOKEN">
                        <tt:Name>PTZ</tt:Name>
                    </tt:PTZConfiguration>
                </trt:Profiles>
            </trt:GetProfilesResponse></env:Body>
        </env:Envelope>"#;

        let profiles = parse_profiles(xml).unwrap();

        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].token, "profile_1");
        assert_eq!(profiles[0].name, "mainStream");
    }

    #[test]
    fn parse_stream_uri_extracts_rtsp_url() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><trt:GetStreamUriResponse xmlns:trt="http://www.onvif.org/ver10/media/wsdl">
                <trt:MediaUri>
                    <tt:Uri xmlns:tt="http://www.onvif.org/ver10/schema">rtsp://192.168.1.50:554/stream1</tt:Uri>
                </trt:MediaUri>
            </trt:GetStreamUriResponse></env:Body>
        </env:Envelope>"#;

        let uri = parse_stream_uri(xml).unwrap();

        assert_eq!(uri, "rtsp://192.168.1.50:554/stream1");
    }

    // Manual live-camera smoke test, not run in CI: set ONVIF_TEST_HOST /
    // ONVIF_TEST_PORT / ONVIF_TEST_USER / ONVIF_TEST_PASS and run with
    // `cargo test -- --ignored onvif_manual_live_camera_smoke_test`.
    #[tokio::test]
    #[ignore]
    async fn onvif_manual_live_camera_smoke_test() {
        let host = std::env::var("ONVIF_TEST_HOST").unwrap();
        let port: u16 = std::env::var("ONVIF_TEST_PORT").unwrap().parse().unwrap();
        let username = std::env::var("ONVIF_TEST_USER").unwrap();
        let password = std::env::var("ONVIF_TEST_PASS").unwrap();
        let creds = OnvifCredentials {
            username: &username,
            password: &password,
        };
        let xaddr = manual_xaddr(&host, port);

        let profiles = get_profiles(&xaddr, &creds).await.expect("get_profiles");
        println!("profiles: {profiles:?}");
        assert!(!profiles.is_empty());

        let uri = get_stream_uri(&xaddr, &creds, &profiles[0].token)
            .await
            .expect("get_stream_uri");
        println!("stream uri: {uri}");
        assert!(uri.starts_with("rtsp://"));

        println!("candidate source ips: {:?}", candidate_source_ips());

        let discovered = discover(Duration::from_secs(4)).await.expect("discover");
        println!("discovered: {discovered:?}");
        assert!(discovered.iter().any(|c| c.xaddr.contains(&host)));
    }

    #[test]
    fn parse_stream_uri_errors_when_missing() {
        let xml = r#"<env:Envelope xmlns:env="http://www.w3.org/2003/05/soap-envelope">
            <env:Body><trt:GetStreamUriResponse xmlns:trt="http://www.onvif.org/ver10/media/wsdl"/></env:Body>
        </env:Envelope>"#;

        assert!(parse_stream_uri(xml).is_err());
    }
}

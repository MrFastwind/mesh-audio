use std::fmt;

pub const MAGIC: [u8; 4] = *b"EBT1";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 32;
pub const MAX_PACKET: usize = 1200;
pub const MAX_PAYLOAD: usize = MAX_PACKET - HEADER_LEN;
pub const MAX_AUDIO_DATA: usize = MAX_PAYLOAD - 8;
pub const BROADCAST_ID: u32 = 0xFFFF_FFFF;

pub const FLAG_ACK_REQ: u8 = 0x01;
pub const FLAG_AUDIO_MARKER: u8 = 0x02;
pub const FLAG_AUDIO_DTX: u8 = 0x04;
pub const FLAG_HELLO_REPLY: u8 = 0x08;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u8),
    BadHeaderLen(u8),
    BadLength,
    TooLarge,
    UnsupportedType(u8),
    InvalidPayload(&'static str),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtocolError::TooShort => write!(f, "packet too short"),
            ProtocolError::BadMagic => write!(f, "bad magic"),
            ProtocolError::UnsupportedVersion(v) => write!(f, "unsupported version {v}"),
            ProtocolError::BadHeaderLen(v) => write!(f, "bad header_len {v}"),
            ProtocolError::BadLength => write!(f, "bad payload length"),
            ProtocolError::TooLarge => write!(f, "packet exceeds max size"),
            ProtocolError::UnsupportedType(t) => write!(f, "unsupported type {t}"),
            ProtocolError::InvalidPayload(s) => write!(f, "invalid payload: {s}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MessageType {
    Hello = 0x01,
    Heartbeat = 0x02,
    GatewayClaim = 0x03,
    GatewayStepdown = 0x04,
    Audio = 0x05,
    Ack = 0x06,
    JoinRequest = 0x07,
    MemberAdmit = 0x08,
    Membership = 0x09,
    MemberRemove = 0x0A,
    PairRequest = 0x0B,
    PairAccept = 0x0C,
    PairReject = 0x0D,
    PairConfirm = 0x0E,
    AudioRoute = 0x0F,
    PlayerCtl = 0x10,
    PromotePeer = 0x11,
    BtInfo = 0x12,
}

impl MessageType {
    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0x01 => Ok(Self::Hello),
            0x02 => Ok(Self::Heartbeat),
            0x03 => Ok(Self::GatewayClaim),
            0x04 => Ok(Self::GatewayStepdown),
            0x05 => Ok(Self::Audio),
            0x06 => Ok(Self::Ack),
            0x07 => Ok(Self::JoinRequest),
            0x08 => Ok(Self::MemberAdmit),
            0x09 => Ok(Self::Membership),
            0x0A => Ok(Self::MemberRemove),
            0x0B => Ok(Self::PairRequest),
            0x0C => Ok(Self::PairAccept),
            0x0D => Ok(Self::PairReject),
            0x0E => Ok(Self::PairConfirm),
            0x0F => Ok(Self::AudioRoute),
            0x10 => Ok(Self::PlayerCtl),
            0x11 => Ok(Self::PromotePeer),
            0x12 => Ok(Self::BtInfo),
            other => Err(ProtocolError::UnsupportedType(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: u8,
    pub msg_type: MessageType,
    pub flags: u8,
    pub header_len: u8,
    pub payload_len: u16,
    pub reserved: u16,
    pub sender_id: u32,
    pub destination_id: u32,
    pub epoch: u32,
    pub sequence: u32,
    pub timestamp: u32,
}

#[derive(Debug, Clone)]
pub struct Decoded<'a> {
    pub header: Header,
    pub payload: &'a [u8],
}

pub fn parse(buf: &[u8]) -> Result<Decoded<'_>, ProtocolError> {
    if buf.len() < HEADER_LEN {
        return Err(ProtocolError::TooShort);
    }
    if buf[0..4] != MAGIC {
        return Err(ProtocolError::BadMagic);
    }
    let version = buf[4];
    if version != VERSION {
        return Err(ProtocolError::UnsupportedVersion(version));
    }
    let msg_type = MessageType::from_u8(buf[5])?;
    let flags = buf[6];
    let header_len = buf[7];
    if header_len as usize != HEADER_LEN {
        return Err(ProtocolError::BadHeaderLen(header_len));
    }
    let payload_len = u16::from_be_bytes([buf[8], buf[9]]);
    if payload_len as usize > MAX_PAYLOAD {
        return Err(ProtocolError::TooLarge);
    }
    let reserved = u16::from_be_bytes([buf[10], buf[11]]);
    let sender_id = u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]);
    let destination_id = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let epoch = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]);
    let sequence = u32::from_be_bytes([buf[24], buf[25], buf[26], buf[27]]);
    let timestamp = u32::from_be_bytes([buf[28], buf[29], buf[30], buf[31]]);
    let expected = HEADER_LEN + payload_len as usize;
    if buf.len() != expected {
        return Err(ProtocolError::BadLength);
    }
    Ok(Decoded {
        header: Header {
            version,
            msg_type,
            flags,
            header_len,
            payload_len,
            reserved,
            sender_id,
            destination_id,
            epoch,
            sequence,
            timestamp,
        },
        payload: &buf[HEADER_LEN..expected],
    })
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    msg_type: MessageType,
    flags: u8,
    sender_id: u32,
    destination_id: u32,
    epoch: u32,
    sequence: u32,
    timestamp: u32,
    payload: &[u8],
) -> Result<Vec<u8>, ProtocolError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(ProtocolError::TooLarge);
    }
    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len());
    buf.extend_from_slice(&MAGIC);
    buf.push(VERSION);
    buf.push(msg_type as u8);
    buf.push(flags);
    buf.push(HEADER_LEN as u8);
    buf.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    buf.extend_from_slice(&0u16.to_be_bytes());
    buf.extend_from_slice(&sender_id.to_be_bytes());
    buf.extend_from_slice(&destination_id.to_be_bytes());
    buf.extend_from_slice(&epoch.to_be_bytes());
    buf.extend_from_slice(&sequence.to_be_bytes());
    buf.extend_from_slice(&timestamp.to_be_bytes());
    buf.extend_from_slice(payload);
    Ok(buf)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloPayload {
    pub version_min: u8,
    pub version_max: u8,
    pub bt_capable: bool,
    pub control_port: u16,
    pub audio_port: u16,
    pub name: String,
}

impl HelloPayload {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let name = self.name.as_bytes();
        if name.is_empty() || name.len() > 63 {
            return Err(ProtocolError::InvalidPayload("hello name length"));
        }
        let mut out = Vec::with_capacity(8 + name.len());
        out.push(self.version_min);
        out.push(self.version_max);
        out.push(if self.bt_capable { 1 } else { 0 });
        out.extend_from_slice(&self.control_port.to_be_bytes());
        out.extend_from_slice(&self.audio_port.to_be_bytes());
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() < 8 {
            return Err(ProtocolError::InvalidPayload("hello too short"));
        }
        let name_len = buf[7] as usize;
        if name_len == 0 || name_len > 63 || buf.len() != 8 + name_len {
            return Err(ProtocolError::InvalidPayload("hello name length"));
        }
        let name = std::str::from_utf8(&buf[8..])
            .map_err(|_| ProtocolError::InvalidPayload("hello utf8"))?
            .to_owned();
        Ok(Self {
            version_min: buf[0],
            version_max: buf[1],
            bt_capable: buf[2] != 0,
            control_port: u16::from_be_bytes([buf[3], buf[4]]),
            audio_port: u16::from_be_bytes([buf[5], buf[6]]),
            name,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeartbeatPayload {
    pub state: u8,
    pub role: u8,
    pub bt_link_quality_pct: u8,
    pub loss_pct: u8,
    pub jitter_ms: u16,
    pub location_age_ms: u32,
    pub location_x_cm: i32,
    pub location_y_cm: i32,
    pub location_z_cm: i32,
    pub bt_rssi_dbm: i8,
    pub reserved: u8,
}

impl HeartbeatPayload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        out.push(self.state);
        out.push(self.role);
        out.push(self.bt_link_quality_pct);
        out.push(self.loss_pct);
        out.extend_from_slice(&self.jitter_ms.to_be_bytes());
        out.extend_from_slice(&self.location_age_ms.to_be_bytes());
        out.extend_from_slice(&self.location_x_cm.to_be_bytes());
        out.extend_from_slice(&self.location_y_cm.to_be_bytes());
        out.extend_from_slice(&self.location_z_cm.to_be_bytes());
        out.push(self.bt_rssi_dbm as u8);
        out.push(self.reserved);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 24 {
            return Err(ProtocolError::InvalidPayload("heartbeat length"));
        }
        Ok(Self {
            state: buf[0],
            role: buf[1],
            bt_link_quality_pct: buf[2],
            loss_pct: buf[3],
            jitter_ms: u16::from_be_bytes([buf[4], buf[5]]),
            location_age_ms: u32::from_be_bytes([buf[6], buf[7], buf[8], buf[9]]),
            location_x_cm: i32::from_be_bytes([buf[10], buf[11], buf[12], buf[13]]),
            location_y_cm: i32::from_be_bytes([buf[14], buf[15], buf[16], buf[17]]),
            location_z_cm: i32::from_be_bytes([buf[18], buf[19], buf[20], buf[21]]),
            bt_rssi_dbm: buf[22] as i8,
            reserved: buf[23],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewayClaimPayload {
    pub bt_endpoint: [u8; 6],
    pub reason: u8,
    pub reserved: u8,
}

impl GatewayClaimPayload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8);
        out.extend_from_slice(&self.bt_endpoint);
        out.push(self.reason);
        out.push(self.reserved);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 8 {
            return Err(ProtocolError::InvalidPayload("gateway_claim length"));
        }
        let mut endpoint = [0u8; 6];
        endpoint.copy_from_slice(&buf[0..6]);
        Ok(Self {
            bt_endpoint: endpoint,
            reason: buf[6],
            reserved: buf[7],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatewayStepdownPayload {
    pub reason: u8,
    pub reserved: [u8; 3],
}

impl GatewayStepdownPayload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4);
        out.push(self.reason);
        out.extend_from_slice(&self.reserved);
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 4 {
            return Err(ProtocolError::InvalidPayload("gateway_stepdown length"));
        }
        Ok(Self {
            reason: buf[0],
            reserved: [buf[1], buf[2], buf[3]],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPayloadHeader {
    pub codec: u8,
    pub channels: u8,
    pub sample_rate_hz: u16,
    pub frame_count: u16,
    pub reserved: u16,
}

impl AudioPayloadHeader {
    pub fn encode(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out[0] = self.codec;
        out[1] = self.channels;
        out[2..4].copy_from_slice(&self.sample_rate_hz.to_be_bytes());
        out[4..6].copy_from_slice(&self.frame_count.to_be_bytes());
        out[6..8].copy_from_slice(&self.reserved.to_be_bytes());
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() < 8 {
            return Err(ProtocolError::InvalidPayload("audio header short"));
        }
        Ok(Self {
            codec: buf[0],
            channels: buf[1],
            sample_rate_hz: u16::from_be_bytes([buf[2], buf[3]]),
            frame_count: u16::from_be_bytes([buf[4], buf[5]]),
            reserved: u16::from_be_bytes([buf[6], buf[7]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AckPayload {
    pub acked_type: u8,
    pub status: u8,
    pub acked_sequence: u32,
    pub reserved: u16,
}

impl AckPayload {
    pub fn encode(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out[0] = self.acked_type;
        out[1] = self.status;
        out[2..6].copy_from_slice(&self.acked_sequence.to_be_bytes());
        out[6..8].copy_from_slice(&self.reserved.to_be_bytes());
        out
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 8 {
            return Err(ProtocolError::InvalidPayload("ack length"));
        }
        Ok(Self {
            acked_type: buf[0],
            status: buf[1],
            acked_sequence: u32::from_be_bytes([buf[2], buf[3], buf[4], buf[5]]),
            reserved: u16::from_be_bytes([buf[6], buf[7]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberAdmitPayload {
    pub device_id: u32,
}

impl MemberAdmitPayload {
    pub fn encode(&self) -> [u8; 4] {
        self.device_id.to_be_bytes()
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 4 {
            return Err(ProtocolError::InvalidPayload("member_admit length"));
        }
        Ok(Self {
            device_id: u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberRemovePayload {
    pub device_id: u32,
}

impl MemberRemovePayload {
    pub fn encode(&self) -> [u8; 4] {
        self.device_id.to_be_bytes()
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 4 {
            return Err(ProtocolError::InvalidPayload("member_remove length"));
        }
        Ok(Self {
            device_id: u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairPayload {
    pub session_id: u32,
}

impl PairPayload {
    pub fn encode(&self) -> [u8; 4] {
        self.session_id.to_be_bytes()
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 4 {
            return Err(ProtocolError::InvalidPayload("pair payload length"));
        }
        Ok(Self {
            session_id: u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipPayload {
    pub members: Vec<u32>,
}

impl MembershipPayload {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.members.is_empty() || self.members.len() > 64 {
            return Err(ProtocolError::InvalidPayload("membership count"));
        }
        let mut out = Vec::with_capacity(1 + self.members.len() * 4);
        out.push(self.members.len() as u8);
        for id in &self.members {
            out.extend_from_slice(&id.to_be_bytes());
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::InvalidPayload("membership short"));
        }
        let count = buf[0] as usize;
        if count == 0 || count > 64 || buf.len() != 1 + count * 4 {
            return Err(ProtocolError::InvalidPayload("membership length"));
        }
        let mut members = Vec::with_capacity(count);
        for i in 0..count {
            let off = 1 + i * 4;
            members.push(u32::from_be_bytes([
                buf[off],
                buf[off + 1],
                buf[off + 2],
                buf[off + 3],
            ]));
        }
        Ok(Self { members })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioRoutePayload {
    pub mode: u8,
    pub reserved: u8,
}

impl AudioRoutePayload {
    pub fn encode(&self) -> [u8; 2] {
        [self.mode, self.reserved]
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 2 {
            return Err(ProtocolError::InvalidPayload("audio_route length"));
        }
        if buf[0] > 2 {
            return Err(ProtocolError::InvalidPayload("audio_route mode"));
        }
        Ok(Self {
            mode: buf[0],
            reserved: buf[1],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerCtlPayload {
    pub command: u8,
    pub reserved: u8,
}

impl PlayerCtlPayload {
    pub fn encode(&self) -> [u8; 2] {
        [self.command, self.reserved]
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 2 {
            return Err(ProtocolError::InvalidPayload("player_ctl length"));
        }
        if buf[0] > 5 {
            return Err(ProtocolError::InvalidPayload("player_ctl command"));
        }
        Ok(Self {
            command: buf[0],
            reserved: buf[1],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromotePayload {
    pub device_id: u32,
}

impl PromotePayload {
    pub fn encode(&self) -> [u8; 4] {
        self.device_id.to_be_bytes()
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() != 4 {
            return Err(ProtocolError::InvalidPayload("promote length"));
        }
        Ok(Self {
            device_id: u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtInfoPayload {
    pub endpoint: [u8; 6],
    pub name: String,
}

impl BtInfoPayload {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let name = self.name.as_bytes();
        if name.len() > 63 {
            return Err(ProtocolError::InvalidPayload("bt_info name length"));
        }
        let mut out = Vec::with_capacity(7 + name.len());
        out.extend_from_slice(&self.endpoint);
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        if buf.len() < 7 {
            return Err(ProtocolError::InvalidPayload("bt_info too short"));
        }
        let name_len = buf[6] as usize;
        if name_len > 63 || buf.len() != 7 + name_len {
            return Err(ProtocolError::InvalidPayload("bt_info length"));
        }
        let name = std::str::from_utf8(&buf[7..])
            .map_err(|_| ProtocolError::InvalidPayload("bt_info utf8"))?
            .to_owned();
        let mut endpoint = [0u8; 6];
        endpoint.copy_from_slice(&buf[0..6]);
        Ok(Self { endpoint, name })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AudioFrame<'a> {
    pub header: AudioPayloadHeader,
    pub data: &'a [u8],
}

#[derive(Debug, Clone)]
pub enum Payload<'a> {
    Hello(HelloPayload),
    Heartbeat(HeartbeatPayload),
    GatewayClaim(GatewayClaimPayload),
    GatewayStepdown(GatewayStepdownPayload),
    Audio(AudioFrame<'a>),
    Ack(AckPayload),
    JoinRequest,
    MemberAdmit(MemberAdmitPayload),
    Membership(MembershipPayload),
    MemberRemove(MemberRemovePayload),
    PairRequest(PairPayload),
    PairAccept(PairPayload),
    PairReject(PairPayload),
    PairConfirm(PairPayload),
    AudioRoute(AudioRoutePayload),
    PlayerCtl(PlayerCtlPayload),
    PromotePeer(PromotePayload),
    BtInfo(BtInfoPayload),
}

pub fn parse_payload<'a>(header: &Header, payload: &'a [u8]) -> Result<Payload<'a>, ProtocolError> {
    match header.msg_type {
        MessageType::Hello => Ok(Payload::Hello(HelloPayload::decode(payload)?)),
        MessageType::Heartbeat => Ok(Payload::Heartbeat(HeartbeatPayload::decode(payload)?)),
        MessageType::GatewayClaim => {
            Ok(Payload::GatewayClaim(GatewayClaimPayload::decode(payload)?))
        }
        MessageType::GatewayStepdown => Ok(Payload::GatewayStepdown(
            GatewayStepdownPayload::decode(payload)?,
        )),
        MessageType::Audio => {
            if payload.len() < 8 || payload.len() > MAX_PAYLOAD {
                return Err(ProtocolError::InvalidPayload("audio length"));
            }
            let audio_header = AudioPayloadHeader::decode(payload)?;
            if audio_header.codec > 2 {
                return Err(ProtocolError::InvalidPayload("audio codec"));
            }
            if audio_header.channels != 1 && audio_header.channels != 2 {
                return Err(ProtocolError::InvalidPayload("audio channels"));
            }
            if audio_header.frame_count == 0 && (header.flags & FLAG_AUDIO_DTX) == 0 {
                return Err(ProtocolError::InvalidPayload("audio frame_count"));
            }
            Ok(Payload::Audio(AudioFrame {
                header: audio_header,
                data: &payload[8..],
            }))
        }
        MessageType::Ack => Ok(Payload::Ack(AckPayload::decode(payload)?)),
        MessageType::JoinRequest => {
            if payload.is_empty() {
                Ok(Payload::JoinRequest)
            } else {
                Err(ProtocolError::InvalidPayload("join_request length"))
            }
        }
        MessageType::MemberAdmit => Ok(Payload::MemberAdmit(MemberAdmitPayload::decode(payload)?)),
        MessageType::Membership => Ok(Payload::Membership(MembershipPayload::decode(payload)?)),
        MessageType::MemberRemove => {
            Ok(Payload::MemberRemove(MemberRemovePayload::decode(payload)?))
        }
        MessageType::PairRequest => Ok(Payload::PairRequest(PairPayload::decode(payload)?)),
        MessageType::PairAccept => Ok(Payload::PairAccept(PairPayload::decode(payload)?)),
        MessageType::PairReject => Ok(Payload::PairReject(PairPayload::decode(payload)?)),
        MessageType::PairConfirm => Ok(Payload::PairConfirm(PairPayload::decode(payload)?)),
        MessageType::AudioRoute => Ok(Payload::AudioRoute(AudioRoutePayload::decode(payload)?)),
        MessageType::PlayerCtl => Ok(Payload::PlayerCtl(PlayerCtlPayload::decode(payload)?)),
        MessageType::PromotePeer => Ok(Payload::PromotePeer(PromotePayload::decode(payload)?)),
        MessageType::BtInfo => Ok(Payload::BtInfo(BtInfoPayload::decode(payload)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(msg_type: MessageType, dst: u32) -> Header {
        Header {
            version: VERSION,
            msg_type,
            flags: 0,
            header_len: HEADER_LEN as u8,
            payload_len: 0,
            reserved: 0,
            sender_id: 7,
            destination_id: dst,
            epoch: 3,
            sequence: 9,
            timestamp: 1234,
        }
    }

    #[test]
    fn roundtrip_packet_header_and_hello() {
        let hello = HelloPayload {
            version_min: 1,
            version_max: 1,
            bt_capable: true,
            control_port: 47100,
            audio_port: 47101,
            name: "node".into(),
        };
        let payload = hello.encode().unwrap();
        let packet = build(MessageType::Hello, 0, 7, BROADCAST_ID, 0, 1, 55, &payload).unwrap();
        let decoded = parse(&packet).unwrap();
        assert_eq!(decoded.header.sender_id, 7);
        assert_eq!(decoded.header.destination_id, BROADCAST_ID);
        assert_eq!(decoded.header.msg_type, MessageType::Hello);
        match parse_payload(&decoded.header, decoded.payload).unwrap() {
            Payload::Hello(h) => assert_eq!(h, hello),
            _ => panic!("wrong payload"),
        }
        let _ = header(MessageType::Hello, 0);
    }

    #[test]
    fn heartbeat_roundtrip() {
        let hb = HeartbeatPayload {
            state: 2,
            role: 2,
            bt_link_quality_pct: 87,
            loss_pct: 2,
            jitter_ms: 12,
            location_age_ms: 50,
            location_x_cm: -100,
            location_y_cm: 200,
            location_z_cm: 30,
            bt_rssi_dbm: -55,
            reserved: 0,
        };
        let payload = hb.encode();
        let packet = build(MessageType::Heartbeat, 0, 7, 8, 4, 1, 99, &payload).unwrap();
        let d = parse(&packet).unwrap();
        match parse_payload(&d.header, d.payload).unwrap() {
            Payload::Heartbeat(v) => assert_eq!(v, hb),
            _ => panic!("wrong payload"),
        }
    }

    #[test]
    fn rejects_bad_packets() {
        assert_eq!(parse(&[0u8; 4]).unwrap_err(), ProtocolError::TooShort);
        let mut packet = build(MessageType::Hello, 0, 1, 2, 0, 0, 0, &[]).unwrap();
        packet[0] = b'X';
        assert_eq!(parse(&packet).unwrap_err(), ProtocolError::BadMagic);
        let mut packet = build(MessageType::Hello, 0, 1, 2, 0, 0, 0, &[]).unwrap();
        packet[7] = 31;
        assert_eq!(parse(&packet).unwrap_err(), ProtocolError::BadHeaderLen(31));
    }

    #[test]
    fn validates_audio_payload() {
        let header = Header {
            version: VERSION,
            msg_type: MessageType::Audio,
            flags: 0,
            header_len: HEADER_LEN as u8,
            payload_len: 10,
            reserved: 0,
            sender_id: 1,
            destination_id: 2,
            epoch: 1,
            sequence: 1,
            timestamp: 1,
        };
        let mut payload = vec![0u8; 10];
        payload[0] = 0;
        payload[1] = 2;
        payload[2..4].copy_from_slice(&48000u16.to_be_bytes());
        payload[4..6].copy_from_slice(&1u16.to_be_bytes());
        match parse_payload(&header, &payload).unwrap() {
            Payload::Audio(frame) => assert_eq!(frame.data.len(), 2),
            _ => panic!("wrong payload"),
        }
        payload[0] = 9;
        assert!(parse_payload(&header, &payload).is_err());
    }

    #[test]
    fn audio_route_payload_roundtrip_and_validation() {
        let payload = AudioRoutePayload {
            mode: 2,
            reserved: 0,
        }
        .encode();
        assert_eq!(payload, [2, 0]);
        let decoded = AudioRoutePayload::decode(&payload).unwrap();
        assert_eq!(decoded.mode, 2);
        assert!(AudioRoutePayload::decode(&[1]).is_err());
        assert!(AudioRoutePayload::decode(&[3, 0]).is_err());
    }

    #[test]
    fn bt_info_payload_roundtrip_and_validation() {
        let payload = BtInfoPayload {
            endpoint: [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01],
            name: "Headset".into(),
        };
        let encoded = payload.encode().unwrap();
        assert_eq!(BtInfoPayload::decode(&encoded).unwrap(), payload);
        assert!(BtInfoPayload::decode(&[]).is_err());
        assert!(BtInfoPayload::decode(&encoded[..encoded.len() - 1]).is_err());
        assert!(BtInfoPayload::decode(&[0u8; 7]).is_ok());
        assert!(BtInfoPayload::decode(&[
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 4, 0xFF, 0xFE, 0xFD, 0xFC
        ])
        .is_err());
        let too_long = BtInfoPayload {
            endpoint: [0u8; 6],
            name: "x".repeat(64),
        };
        assert!(too_long.encode().is_err());
    }

    #[test]
    fn player_ctl_payload_roundtrip_and_validation() {
        let payload = PlayerCtlPayload {
            command: 2,
            reserved: 0,
        }
        .encode();
        assert_eq!(payload, [2, 0]);
        assert_eq!(PlayerCtlPayload::decode(&payload).unwrap().command, 2);
        assert!(PlayerCtlPayload::decode(&[2]).is_err());
        assert!(PlayerCtlPayload::decode(&[6, 0]).is_err());
    }
}

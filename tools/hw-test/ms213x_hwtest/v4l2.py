# SPDX-License-Identifier: GPL-2.0-only
"""Zero-dependency ctypes Linux V4L2 mmap capture and protocol diagnostics."""

from __future__ import annotations

import ctypes
from dataclasses import dataclass, field
import errno
import fcntl
import mmap
import os
import select
import struct
import time
from typing import Any

# Linux ioctl direction bits (x86_64 / aarch64 / riscv64 standard asm-generic).
_IOC_NRBITS = 8
_IOC_TYPEBITS = 8
_IOC_SIZEBITS = 14
_IOC_DIRBITS = 2

_IOC_NRSHIFT = 0
_IOC_TYPESHIFT = _IOC_NRSHIFT + _IOC_NRBITS
_IOC_SIZESHIFT = _IOC_TYPESHIFT + _IOC_TYPEBITS
_IOC_DIRSHIFT = _IOC_SIZESHIFT + _IOC_SIZEBITS

_IOC_NONE = 0
_IOC_WRITE = 1
_IOC_READ = 2


def _ioc(direction: int, ioc_type: str, nr: int, size: int) -> int:
    return (
        (direction << _IOC_DIRSHIFT)
        | (ord(ioc_type) << _IOC_TYPESHIFT)
        | (nr << _IOC_NRSHIFT)
        | (size << _IOC_SIZESHIFT)
    )


def _ior(ioc_type: str, nr: int, struct_cls: type) -> int:
    return _ioc(_IOC_READ, ioc_type, nr, ctypes.sizeof(struct_cls))


def _iow(ioc_type: str, nr: int, struct_cls: type) -> int:
    return _ioc(_IOC_WRITE, ioc_type, nr, ctypes.sizeof(struct_cls))


def _iowr(ioc_type: str, nr: int, struct_cls: type) -> int:
    return _ioc(_IOC_READ | _IOC_WRITE, ioc_type, nr, ctypes.sizeof(struct_cls))


# V4L2 constants.
V4L2_BUF_TYPE_VIDEO_CAPTURE = 1
V4L2_MEMORY_MMAP = 1
V4L2_FIELD_ANY = 0
V4L2_FIELD_NONE = 1

V4L2_FRMSIZE_TYPE_DISCRETE = 1
V4L2_FRMSIZE_TYPE_CONTINUOUS = 2
V4L2_FRMSIZE_TYPE_STEPWISE = 3

V4L2_FRMIVAL_TYPE_DISCRETE = 1
V4L2_FRMIVAL_TYPE_CONTINUOUS = 2
V4L2_FRMIVAL_TYPE_STEPWISE = 3

V4L2_BUF_FLAG_ERROR = 0x00000040

# Common V4L2 User Controls (UVC Processing Unit).
V4L2_CID_BASE = 0x00980900
V4L2_CID_BRIGHTNESS = V4L2_CID_BASE + 0
V4L2_CID_CONTRAST = V4L2_CID_BASE + 1
V4L2_CID_SATURATION = V4L2_CID_BASE + 2
V4L2_CID_HUE = V4L2_CID_BASE + 3


def str_to_fourcc(code: str) -> int:
    """Convert 4-character pixel format string (e.g. 'YUYV') to V4L2 u32."""
    raw = code.encode("ascii")
    if len(raw) != 4:
        raise ValueError(f"fourcc must be 4 ASCII chars: {code!r}")
    return struct.unpack("<I", raw)[0]


def fourcc_to_str(val: int) -> str:
    """Convert V4L2 u32 pixelformat to 4-character ASCII string."""
    raw = struct.pack("<I", val & 0xFFFFFFFF)
    return "".join(chr(b) if 32 <= b < 127 else "?" for b in raw)


def expected_raw_bytes(fourcc: str, width: int, height: int) -> int | None:
    """Return expected frame byte size for uncompressed pixel formats, or None."""
    fc = fourcc.upper()
    if fc in ("YUYV", "YUY2", "UYVY"):
        return width * height * 2
    if fc in ("NV12", "YU12", "YV12"):
        return (width * height * 3) // 2
    if fc in ("BGR3", "RGB3"):
        return width * height * 3
    if fc in ("BGR4", "RGB4", "XBGR", "XRGB"):
        return width * height * 4
    return None


def validate_mjpeg(data: bytes) -> tuple[bool, str]:
    """Validate basic JPEG SOI (FFD8) and EOI (FFD9) framing."""
    if len(data) < 4:
        return False, f"truncated MJPEG ({len(data)} bytes)"
    if data[0] != 0xFF or data[1] != 0xD8:
        return False, f"missing SOI FFD8 (got {data[:2].hex()})"
    # Some UVC bridges pad trailing NUL bytes after FFD9.
    trimmed = data.rstrip(b"\x00")
    if len(trimmed) < 4 or trimmed[-2] != 0xFF or trimmed[-1] != 0xD9:
        tail = trimmed[-2:].hex() if len(trimmed) >= 2 else ""
        return False, f"missing EOI FFD9 (tail {tail})"
    return True, "ok"


# V4L2 ctypes structures (64-bit Linux ABI compatible via ctypes.c_long / c_ulong).
class v4l2_capability(ctypes.Structure):
    _fields_ = [
        ("driver", ctypes.c_char * 16),
        ("card", ctypes.c_char * 32),
        ("bus_info", ctypes.c_char * 32),
        ("version", ctypes.c_uint32),
        ("capabilities", ctypes.c_uint32),
        ("device_caps", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32 * 3),
    ]


class v4l2_fmtdesc(ctypes.Structure):
    _fields_ = [
        ("index", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("flags", ctypes.c_uint32),
        ("description", ctypes.c_char * 32),
        ("pixelformat", ctypes.c_uint32),
        ("mbus_code", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32 * 3),
    ]


class v4l2_frmsize_discrete(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
    ]


class v4l2_frmsize_stepwise(ctypes.Structure):
    _fields_ = [
        ("min_width", ctypes.c_uint32),
        ("max_width", ctypes.c_uint32),
        ("step_width", ctypes.c_uint32),
        ("min_height", ctypes.c_uint32),
        ("max_height", ctypes.c_uint32),
        ("step_height", ctypes.c_uint32),
    ]


class _frmsize_union(ctypes.Union):
    _fields_ = [
        ("discrete", v4l2_frmsize_discrete),
        ("stepwise", v4l2_frmsize_stepwise),
    ]


class v4l2_frmsizeenum(ctypes.Structure):
    _fields_ = [
        ("index", ctypes.c_uint32),
        ("pixel_format", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("u", _frmsize_union),
        ("reserved", ctypes.c_uint32 * 2),
    ]


class v4l2_fract(ctypes.Structure):
    _fields_ = [
        ("numerator", ctypes.c_uint32),
        ("denominator", ctypes.c_uint32),
    ]


class v4l2_frmival_stepwise(ctypes.Structure):
    _fields_ = [
        ("min", v4l2_fract),
        ("max", v4l2_fract),
        ("step", v4l2_fract),
    ]


class _frmival_union(ctypes.Union):
    _fields_ = [
        ("discrete", v4l2_fract),
        ("stepwise", v4l2_frmival_stepwise),
    ]


class v4l2_frmivalenum(ctypes.Structure):
    _fields_ = [
        ("index", ctypes.c_uint32),
        ("pixel_format", ctypes.c_uint32),
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("u", _frmival_union),
        ("reserved", ctypes.c_uint32 * 2),
    ]


class v4l2_pix_format(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
        ("pixelformat", ctypes.c_uint32),
        ("field", ctypes.c_uint32),
        ("bytesperline", ctypes.c_uint32),
        ("sizeimage", ctypes.c_uint32),
        ("colorspace", ctypes.c_uint32),
        ("priv", ctypes.c_uint32),
        ("flags", ctypes.c_uint32),
        ("ycbcr_enc", ctypes.c_uint32),
        ("quantization", ctypes.c_uint32),
        ("xfer_func", ctypes.c_uint32),
    ]


class _fmt_union(ctypes.Union):
    _fields_ = [
        ("pix", v4l2_pix_format),
        ("raw_data", ctypes.c_uint8 * 200),
    ]


class v4l2_format(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_uint32),
        # On 64-bit Linux, union fmt is 8-byte aligned because of v4l2_window pointers.
        ("_pad", ctypes.c_uint32),
        ("fmt", _fmt_union),
    ]


class v4l2_captureparm(ctypes.Structure):
    _fields_ = [
        ("capability", ctypes.c_uint32),
        ("capturemode", ctypes.c_uint32),
        ("timeperframe", v4l2_fract),
        ("extendedmode", ctypes.c_uint32),
        ("readbuffers", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32 * 4),
    ]


class _parm_union(ctypes.Union):
    _fields_ = [
        ("capture", v4l2_captureparm),
        ("raw_data", ctypes.c_uint8 * 200),
    ]


class v4l2_streamparm(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_uint32),
        ("parm", _parm_union),
    ]


class v4l2_requestbuffers(ctypes.Structure):
    _fields_ = [
        ("count", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("memory", ctypes.c_uint32),
        ("capabilities", ctypes.c_uint32),
        ("flags", ctypes.c_uint8),
        ("reserved", ctypes.c_uint8 * 3),
    ]


class timeval(ctypes.Structure):
    _fields_ = [
        ("tv_sec", ctypes.c_long),
        ("tv_usec", ctypes.c_long),
    ]


class v4l2_timecode(ctypes.Structure):
    _fields_ = [
        ("type", ctypes.c_uint32),
        ("flags", ctypes.c_uint32),
        ("frames", ctypes.c_uint8),
        ("seconds", ctypes.c_uint8),
        ("minutes", ctypes.c_uint8),
        ("hours", ctypes.c_uint8),
        ("userbits", ctypes.c_uint8 * 4),
    ]


class _buf_m_union(ctypes.Union):
    _fields_ = [
        ("offset", ctypes.c_uint32),
        ("userptr", ctypes.c_ulong),
        ("planes", ctypes.c_void_p),
        ("fd", ctypes.c_int32),
    ]


class v4l2_buffer(ctypes.Structure):
    _fields_ = [
        ("index", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("bytesused", ctypes.c_uint32),
        ("flags", ctypes.c_uint32),
        ("field", ctypes.c_uint32),
        ("timestamp", timeval),
        ("timecode", v4l2_timecode),
        ("sequence", ctypes.c_uint32),
        ("memory", ctypes.c_uint32),
        ("m", _buf_m_union),
        ("length", ctypes.c_uint32),
        ("reserved2", ctypes.c_uint32),
        ("request_fd", ctypes.c_int32),
    ]


class v4l2_control(ctypes.Structure):
    _fields_ = [
        ("id", ctypes.c_uint32),
        ("value", ctypes.c_int32),
    ]


class v4l2_queryctrl(ctypes.Structure):
    _fields_ = [
        ("id", ctypes.c_uint32),
        ("type", ctypes.c_uint32),
        ("name", ctypes.c_char * 32),
        ("minimum", ctypes.c_int32),
        ("maximum", ctypes.c_int32),
        ("step", ctypes.c_int32),
        ("default_value", ctypes.c_int32),
        ("flags", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32 * 2),
    ]


# V4L2 ioctl request codes.
VIDIOC_QUERYCAP = _ior("V", 0, v4l2_capability)
VIDIOC_ENUM_FMT = _iowr("V", 2, v4l2_fmtdesc)
VIDIOC_G_FMT = _iowr("V", 4, v4l2_format)
VIDIOC_S_FMT = _iowr("V", 5, v4l2_format)
VIDIOC_REQBUFS = _iowr("V", 8, v4l2_requestbuffers)
VIDIOC_QUERYBUF = _iowr("V", 9, v4l2_buffer)
VIDIOC_QBUF = _iowr("V", 15, v4l2_buffer)
VIDIOC_DQBUF = _iowr("V", 17, v4l2_buffer)
VIDIOC_STREAMON = _iow("V", 18, ctypes.c_int)
VIDIOC_STREAMOFF = _iow("V", 19, ctypes.c_int)
VIDIOC_G_PARM = _iowr("V", 21, v4l2_streamparm)
VIDIOC_S_PARM = _iowr("V", 22, v4l2_streamparm)
VIDIOC_G_CTRL = _iowr("V", 27, v4l2_control)
VIDIOC_S_CTRL = _iowr("V", 28, v4l2_control)
VIDIOC_QUERYCTRL = _iowr("V", 36, v4l2_queryctrl)
VIDIOC_ENUM_FRAMESIZES = _iowr("V", 74, v4l2_frmsizeenum)
VIDIOC_ENUM_FRAMEINTERVALS = _iowr("V", 75, v4l2_frmivalenum)


def _xioctl(fd: int, req: int, arg: Any) -> None:
    while True:
        try:
            fcntl.ioctl(fd, req, arg)
            return
        except OSError as exc:
            if exc.errno == errno.EINTR:
                continue
            raise


@dataclass
class FrameInfo:
    """Captured video frame with metadata and monotonic receive timestamp."""

    data: bytes
    fourcc: str
    width: int
    height: int
    bytesused: int
    flags: int
    sequence: int
    monotonic_ns: int
    v4l2_ts_us: int


@dataclass
class CaptureStats:
    """Aggregated protocol statistics for a V4L2 capture burst."""

    fourcc: str
    width: int
    height: int
    fps_requested: float
    total_dqbuf: int = 0
    valid_frames: int = 0
    zero_byte_frames: int = 0
    error_flag_frames: int = 0
    short_frames: int = 0
    mjpeg_invalid_frames: int = 0
    timeouts: int = 0
    seq_gaps: int = 0
    fps_measured: float = 0.0
    first_frame_ms: float = 0.0
    errors: list[str] = field(default_factory=list)


def query_capability(dev_path: str) -> dict[str, Any]:
    """Query V4L2 capability strings and flags for a video node."""
    fd = os.open(dev_path, os.O_RDWR | os.O_NONBLOCK)
    try:
        cap = v4l2_capability()
        _xioctl(fd, VIDIOC_QUERYCAP, cap)
        return {
            "driver": cap.driver.decode("ascii", errors="replace"),
            "card": cap.card.decode("ascii", errors="replace"),
            "bus_info": cap.bus_info.decode("ascii", errors="replace"),
            "version": cap.version,
            "capabilities": cap.capabilities,
            "device_caps": cap.device_caps,
        }
    finally:
        os.close(fd)


def enumerate_formats(dev_path: str) -> list[dict[str, Any]]:
    """Enumerate all advertised V4L2 capture formats, sizes, and frame intervals."""
    fd = os.open(dev_path, os.O_RDWR | os.O_NONBLOCK)
    formats: list[dict[str, Any]] = []
    try:
        idx = 0
        while True:
            fdsc = v4l2_fmtdesc()
            fdsc.index = idx
            fdsc.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
            try:
                _xioctl(fd, VIDIOC_ENUM_FMT, fdsc)
            except OSError as exc:
                if exc.errno == errno.EINVAL:
                    break
                raise
            fc_str = fourcc_to_str(fdsc.pixelformat)
            sizes: list[dict[str, Any]] = []
            s_idx = 0
            while True:
                fs = v4l2_frmsizeenum()
                fs.index = s_idx
                fs.pixel_format = fdsc.pixelformat
                try:
                    _xioctl(fd, VIDIOC_ENUM_FRAMESIZES, fs)
                except OSError as exc:
                    if exc.errno == errno.EINVAL:
                        break
                    raise
                if fs.type == V4L2_FRMSIZE_TYPE_DISCRETE:
                    w = int(fs.u.discrete.width)
                    h = int(fs.u.discrete.height)
                    fps_list: list[float] = []
                    i_idx = 0
                    while True:
                        fi = v4l2_frmivalenum()
                        fi.index = i_idx
                        fi.pixel_format = fdsc.pixelformat
                        fi.width = w
                        fi.height = h
                        try:
                            _xioctl(fd, VIDIOC_ENUM_FRAMEINTERVALS, fi)
                        except OSError as exc:
                            if exc.errno == errno.EINVAL:
                                break
                            raise
                        if fi.type == V4L2_FRMIVAL_TYPE_DISCRETE and fi.u.discrete.numerator > 0:
                            fps_val = round(fi.u.discrete.denominator / fi.u.discrete.numerator, 3)
                            fps_list.append(fps_val)
                        i_idx += 1
                    sizes.append({"width": w, "height": h, "fps": sorted(set(fps_list), reverse=True)})
                s_idx += 1

            formats.append(
                {
                    "fourcc": fc_str,
                    "description": fdsc.description.decode("ascii", errors="replace"),
                    "flags": int(fdsc.flags),
                    "sizes": sizes,
                }
            )
            idx += 1
    finally:
        os.close(fd)
    return formats


def query_ctrl(dev_path: str, cid: int) -> dict[str, Any] | None:
    """Query V4L2 control metadata (min/max/step/default) or return None."""
    fd = os.open(dev_path, os.O_RDWR | os.O_NONBLOCK)
    try:
        qc = v4l2_queryctrl()
        qc.id = cid
        _xioctl(fd, VIDIOC_QUERYCTRL, qc)
        return {
            "id": int(qc.id),
            "name": qc.name.decode("ascii", errors="replace"),
            "min": int(qc.minimum),
            "max": int(qc.maximum),
            "step": int(qc.step),
            "default": int(qc.default_value),
            "flags": int(qc.flags),
        }
    except OSError:
        return None
    finally:
        os.close(fd)


def get_ctrl(dev_path: str, cid: int) -> int | None:
    """Read current V4L2 control integer value."""
    fd = os.open(dev_path, os.O_RDWR | os.O_NONBLOCK)
    try:
        ctrl = v4l2_control(id=cid)
        _xioctl(fd, VIDIOC_G_CTRL, ctrl)
        return int(ctrl.value)
    except OSError:
        return None
    finally:
        os.close(fd)


def set_ctrl(dev_path: str, cid: int, value: int) -> bool:
    """Set V4L2 control integer value."""
    fd = os.open(dev_path, os.O_RDWR | os.O_NONBLOCK)
    try:
        ctrl = v4l2_control(id=cid, value=int(value))
        _xioctl(fd, VIDIOC_S_CTRL, ctrl)
        return True
    except OSError:
        return False
    finally:
        os.close(fd)


class V4L2Capture:
    """Zero-dependency V4L2 mmap video capture session."""

    def __init__(
        self,
        dev_path: str,
        width: int,
        height: int,
        fourcc: str,
        fps: float = 60.0,
        num_buffers: int = 4,
    ) -> None:
        self.dev_path = dev_path
        self.req_width = width
        self.req_height = height
        self.req_fourcc = fourcc
        self.req_fps = fps
        self.num_buffers = max(2, num_buffers)

        self.fd: int = -1
        self.actual_width: int = width
        self.actual_height: int = height
        self.actual_fourcc: str = fourcc
        self.actual_sizeimage: int = 0
        self._mmaps: list[mmap.mmap] = []
        self._streaming: bool = False

    def open(self) -> "V4L2Capture":
        self.fd = os.open(self.dev_path, os.O_RDWR | os.O_NONBLOCK)
        try:
            fmt = v4l2_format()
            fmt.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
            fmt.fmt.pix.width = self.req_width
            fmt.fmt.pix.height = self.req_height
            fmt.fmt.pix.pixelformat = str_to_fourcc(self.req_fourcc)
            fmt.fmt.pix.field = V4L2_FIELD_NONE
            _xioctl(self.fd, VIDIOC_S_FMT, fmt)

            self.actual_width = int(fmt.fmt.pix.width)
            self.actual_height = int(fmt.fmt.pix.height)
            self.actual_fourcc = fourcc_to_str(fmt.fmt.pix.pixelformat)
            self.actual_sizeimage = int(fmt.fmt.pix.sizeimage)

            if self.req_fps > 0:
                parm = v4l2_streamparm()
                parm.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
                parm.parm.capture.timeperframe.numerator = 1000
                parm.parm.capture.timeperframe.denominator = int(round(self.req_fps * 1000))
                try:
                    _xioctl(self.fd, VIDIOC_S_PARM, parm)
                except OSError:
                    pass

            req = v4l2_requestbuffers()
            req.count = self.num_buffers
            req.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
            req.memory = V4L2_MEMORY_MMAP
            _xioctl(self.fd, VIDIOC_REQBUFS, req)
            if req.count < 2:
                raise RuntimeError(f"V4L2 driver returned too few buffers: {req.count}")

            for i in range(req.count):
                buf = v4l2_buffer()
                buf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
                buf.memory = V4L2_MEMORY_MMAP
                buf.index = i
                _xioctl(self.fd, VIDIOC_QUERYBUF, buf)
                mm = mmap.mmap(
                    self.fd,
                    buf.length,
                    mmap.MAP_SHARED,
                    mmap.PROT_READ | mmap.PROT_WRITE,
                    offset=buf.m.offset,
                )
                self._mmaps.append(mm)
                _xioctl(self.fd, VIDIOC_QBUF, buf)

            btype = ctypes.c_int(V4L2_BUF_TYPE_VIDEO_CAPTURE)
            _xioctl(self.fd, VIDIOC_STREAMON, btype)
            self._streaming = True
            return self
        except Exception:
            self.close()
            raise

    def read_frame(self, timeout_s: float = 2.0) -> FrameInfo | None:
        """Dequeue one frame, copy its bytes, and immediately re-queue the buffer."""
        if not self._streaming or self.fd < 0:
            raise RuntimeError("V4L2Capture is not streaming")

        rlist, _, _ = select.select([self.fd], [], [], timeout_s)
        if not rlist:
            return None

        buf = v4l2_buffer()
        buf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
        buf.memory = V4L2_MEMORY_MMAP
        _xioctl(self.fd, VIDIOC_DQBUF, buf)
        now_ns = time.monotonic_ns()

        try:
            nbytes = int(buf.bytesused)
            mm = self._mmaps[buf.index]
            data = mm[:nbytes] if nbytes > 0 else b""
            ts_us = int(buf.timestamp.tv_sec) * 1_000_000 + int(buf.timestamp.tv_usec)
            return FrameInfo(
                data=data,
                fourcc=self.actual_fourcc,
                width=self.actual_width,
                height=self.actual_height,
                bytesused=nbytes,
                flags=int(buf.flags),
                sequence=int(buf.sequence),
                monotonic_ns=now_ns,
                v4l2_ts_us=ts_us,
            )
        finally:
            qbuf = v4l2_buffer()
            qbuf.type = V4L2_BUF_TYPE_VIDEO_CAPTURE
            qbuf.memory = V4L2_MEMORY_MMAP
            qbuf.index = buf.index
            _xioctl(self.fd, VIDIOC_QBUF, qbuf)

    def close(self) -> None:
        if self._streaming and self.fd >= 0:
            try:
                btype = ctypes.c_int(V4L2_BUF_TYPE_VIDEO_CAPTURE)
                _xioctl(self.fd, VIDIOC_STREAMOFF, btype)
            except OSError:
                pass
            self._streaming = False
        for mm in self._mmaps:
            try:
                mm.close()
            except Exception:
                pass
        self._mmaps.clear()
        if self.fd >= 0:
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.fd = -1

    def __enter__(self) -> "V4L2Capture":
        return self.open()

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        self.close()


def capture_burst(
    dev_path: str,
    width: int,
    height: int,
    fourcc: str,
    fps: float = 60.0,
    num_frames: int = 10,
    timeout_s: float = 2.0,
    keep_last_frame: bool = False,
) -> tuple[CaptureStats, FrameInfo | None]:
    """Capture a short burst and collect zero-byte, error-flag, and MJPEG metrics."""
    stats = CaptureStats(
        fourcc=fourcc,
        width=width,
        height=height,
        fps_requested=fps,
    )
    last_good: FrameInfo | None = None
    ts_list: list[int] = []
    last_seq: int | None = None
    t_start = time.monotonic()

    try:
        with V4L2Capture(dev_path, width, height, fourcc, fps=fps) as cap:
            stats.width = cap.actual_width
            stats.height = cap.actual_height
            stats.fourcc = cap.actual_fourcc
            exp_bytes = expected_raw_bytes(cap.actual_fourcc, cap.actual_width, cap.actual_height)

            for _ in range(num_frames):
                frame = cap.read_frame(timeout_s=timeout_s)
                if frame is None:
                    stats.timeouts += 1
                    continue
                stats.total_dqbuf += 1
                if stats.first_frame_ms == 0.0:
                    stats.first_frame_ms = round((time.monotonic() - t_start) * 1000.0, 2)

                if last_seq is not None and frame.sequence > last_seq + 1:
                    stats.seq_gaps += frame.sequence - last_seq - 1
                last_seq = frame.sequence

                if frame.bytesused == 0:
                    stats.zero_byte_frames += 1
                    continue
                if frame.flags & V4L2_BUF_FLAG_ERROR:
                    stats.error_flag_frames += 1
                    continue

                if exp_bytes is not None:
                    if frame.bytesused != exp_bytes:
                        stats.short_frames += 1
                        continue
                elif cap.actual_fourcc.upper() == "MJPG":
                    ok, _ = validate_mjpeg(frame.data)
                    if not ok:
                        stats.mjpeg_invalid_frames += 1
                        continue

                stats.valid_frames += 1
                ts_list.append(frame.monotonic_ns)
                if keep_last_frame:
                    last_good = frame
    except Exception as exc:
        stats.errors.append(str(exc))

    if len(ts_list) >= 2:
        dt_s = (ts_list[-1] - ts_list[0]) / 1e9
        if dt_s > 0:
            stats.fps_measured = round((len(ts_list) - 1) / dt_s, 2)

    return stats, last_good


def open_close_storm(
    dev_path: str,
    width: int = 1920,
    height: int = 1080,
    fourcc: str = "YUYV",
    fps: float = 30.0,
    iterations: int = 10,
) -> dict[str, Any]:
    """Run rapid V4L2 open -> streamon -> 1 frame -> streamoff -> close storm."""
    ok_iters = 0
    zero_byte_total = 0
    err_flag_total = 0
    failures: list[str] = []
    t0 = time.monotonic()

    for i in range(iterations):
        try:
            with V4L2Capture(dev_path, width, height, fourcc, fps=fps) as cap:
                got_valid = False
                for _ in range(3):
                    frame = cap.read_frame(timeout_s=2.0)
                    if frame is None:
                        continue
                    if frame.bytesused == 0:
                        zero_byte_total += 1
                        continue
                    if frame.flags & V4L2_BUF_FLAG_ERROR:
                        err_flag_total += 1
                        continue
                    got_valid = True
                    break
                if got_valid:
                    ok_iters += 1
                else:
                    failures.append(f"iter {i}: no valid frame")
        except Exception as exc:
            failures.append(f"iter {i}: {exc}")

    return {
        "iterations": iterations,
        "succeeded": ok_iters,
        "failed": iterations - ok_iters,
        "zero_byte_frames": zero_byte_total,
        "error_flag_frames": err_flag_total,
        "elapsed_s": round(time.monotonic() - t0, 2),
        "errors": failures[:10],
    }

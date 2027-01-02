#pragma once

#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <string>

#if defined(__linux__) || defined(__unix__)
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#elif defined(_WIN32)
#include <windows.h>
#endif

// Exact binary layout matching `core/crates/core-forza/src/shm.rs` & `parser.rs` (SHM v2: 60Hz x 60s trace ring).
constexpr uint32_t WL_FORZA_SHM_VERSION = 2;
constexpr size_t WL_FORZA_MAX_DRIVERS = 16;
constexpr size_t WL_FORZA_TRACK_POINTS = 2048;
constexpr size_t WL_FORZA_TRACE_POINTS = 3600;
constexpr size_t WL_FORZA_G_TRAIL_POINTS = 64;
constexpr size_t WL_FORZA_HEADER_SIZE = 128;

constexpr uint32_t WL_FORZA_ACTIVE_STREAMING = 1u << 0;
constexpr uint32_t WL_FORZA_ACTIVE_DEMO = 1u << 1;
constexpr uint32_t WL_FORZA_ACTIVE_DEMO_DUAL = 1u << 2;
constexpr uint32_t WL_FORZA_ACTIVE_DUAL_PK = 1u << 3;
constexpr uint32_t WL_FORZA_ACTIVE_RECORDING = 1u << 4;
constexpr uint32_t WL_FORZA_ACTIVE_UDP_LISTENING = 1u << 5;
constexpr uint32_t WL_FORZA_ACTIVE_AUTO_RESET = 1u << 6;

constexpr uint32_t WL_FORZA_FLAG_RACE_ON = 1u << 0;

struct ForzaTrackPoint {
    float x;
    float z;
    float speed_kph;
};

struct ForzaTracePoint {
    float t_sec;
    float speed_kph;
    float rpm_norm;
    float throttle;
};

struct ForzaGPoint {
    float g_lat;
    float g_long;
};

struct ForzaTelemetryFrame {
    float rpm, max_rpm, idle_rpm;
    float speed_mps, speed_kph, speed_mph;
    float power_kw, power_hp, torque_nm;
    float boost_psi, boost_bar, fuel;
    float g_lat, g_long, g_vert;
    float vel_x, vel_y, vel_z;
    float pitch_deg, roll_deg, yaw_deg;
    float pos_x, pos_y, pos_z;
    float throttle, brake, clutch, handbrake;
    float steer, driving_line, ai_brake_diff, drift_deg;
    float balance;
    float tire_temp_c[4];
    float tire_slip[4];
    float tire_slip_ratio[4];
    float tire_slip_angle[4];
    float tire_susp[4];
    float tire_wear[4];
    float wheel_speed[4];
    float puddle[4];
    float surface_rumble[4];
    float distance_m, best_lap_s, last_lap_s, current_lap_s, race_time_s;
    float max_puddle, smash_vel_diff, smash_mass;
    uint32_t rumble_strip_mask, flags, gear_raw;
    int32_t car_ordinal, car_class_raw, car_pi, drivetrain, cylinders;
    int32_t track_ordinal, lap_number, race_position;
    uint32_t car_group, timestamp_ms;
    uint64_t sample_mono_ns;
    uint32_t reserved[4];
};
static_assert(sizeof(ForzaTelemetryFrame) == 384, "ForzaTelemetryFrame ABI mismatch");

struct ForzaDriverSlot {
    uint64_t seq;
    uint32_t active;
    uint32_t driver_hz_x10;
    uint64_t last_rx_unix_ms;
    uint64_t last_rx_mono_ns;
    float top_speed_kph;
    float peak_g;
    float peak_drift_deg;
    float air_current_s;
    float air_best_s;
    float accel_result_s;
    uint32_t accel_phase;
    uint32_t impact_active;
    uint32_t id_len;
    uint32_t name_len;
    uint32_t car_name_len;
    uint32_t game_id;
    char id_utf8[64];
    char name_utf8[64];
    char car_name_utf8[96];
    ForzaTelemetryFrame prev;
    ForzaTelemetryFrame curr;
};
static_assert(sizeof(ForzaDriverSlot) == 1072, "ForzaDriverSlot ABI mismatch");

constexpr size_t WL_OFFSET_DRIVERS = WL_FORZA_HEADER_SIZE;
constexpr size_t WL_OFFSET_TRACK_A = WL_OFFSET_DRIVERS + WL_FORZA_MAX_DRIVERS * sizeof(ForzaDriverSlot);
constexpr size_t WL_TRACK_RING_BYTES = 32 + WL_FORZA_TRACK_POINTS * sizeof(ForzaTrackPoint);
constexpr size_t WL_OFFSET_TRACK_B = WL_OFFSET_TRACK_A + WL_TRACK_RING_BYTES;
constexpr size_t WL_OFFSET_TRACE = WL_OFFSET_TRACK_B + WL_TRACK_RING_BYTES;
constexpr size_t WL_TRACE_RING_BYTES = 32 + WL_FORZA_TRACE_POINTS * sizeof(ForzaTracePoint);
constexpr size_t WL_OFFSET_G_TRAIL = WL_OFFSET_TRACE + WL_TRACE_RING_BYTES;
constexpr size_t WL_G_TRAIL_BYTES = 16 + WL_FORZA_G_TRAIL_POINTS * sizeof(ForzaGPoint);
constexpr size_t WL_FORZA_SHM_TOTAL_BYTES = WL_OFFSET_G_TRAIL + WL_G_TRAIL_BYTES;
static_assert(WL_OFFSET_DRIVERS == 128, "SHM v2 OFFSET_DRIVERS mismatch");
static_assert(WL_OFFSET_TRACK_A == 17280, "SHM v2 OFFSET_TRACK_A mismatch");
static_assert(WL_OFFSET_TRACK_B == 41888, "SHM v2 OFFSET_TRACK_B mismatch");
static_assert(WL_OFFSET_TRACE == 66496, "SHM v2 OFFSET_TRACE mismatch");
static_assert(WL_TRACE_RING_BYTES == 57632, "SHM v2 TRACE_RING_BYTES mismatch");
static_assert(WL_OFFSET_G_TRAIL == 124128, "SHM v2 OFFSET_G_TRAIL mismatch");
static_assert(WL_FORZA_SHM_TOTAL_BYTES == 124656, "SHM v2 TOTAL_BYTES mismatch");

struct ForzaShmHeader {
    uint32_t active_flags = 0;
    uint32_t driver_count = 0;
    uint64_t generation = 0;
    uint32_t primary_idx = 0;
    uint32_t secondary_idx = UINT32_MAX;
    uint32_t udp_hz_x10 = 0;
    uint32_t game_profile = 0;
    uint32_t detected_game = 0;
    bool use_imperial = false;
    uint32_t auto_reset_seq = 0;

    bool isStreaming() const { return (active_flags & WL_FORZA_ACTIVE_STREAMING) != 0; }
    bool isAutoReset() const { return (active_flags & WL_FORZA_ACTIVE_AUTO_RESET) != 0; }
    float udpHz() const { return static_cast<float>(udp_hz_x10) / 10.0f; }
};

class ForzaShmReader {
public:
    ForzaShmReader() = default;
    ~ForzaShmReader() { close(); }
    ForzaShmReader(const ForzaShmReader&) = delete;
    ForzaShmReader& operator=(const ForzaShmReader&) = delete;

    bool isOpen() const { return m_base != nullptr; }

    bool open(const std::string& path) {
        if (m_base && m_path == path) return true;
        close();
#if defined(__linux__) || defined(__unix__)
        int fd = ::open(path.c_str(), O_RDONLY);
        if (fd < 0) return false;
        struct stat st{};
        if (::fstat(fd, &st) != 0 || static_cast<size_t>(st.st_size) < WL_FORZA_SHM_TOTAL_BYTES) {
            ::close(fd);
            return false;
        }
        void* ptr = ::mmap(nullptr, WL_FORZA_SHM_TOTAL_BYTES, PROT_READ, MAP_SHARED, fd, 0);
        ::close(fd);
        if (ptr == MAP_FAILED) return false;
        m_base = static_cast<const uint8_t*>(ptr);
        m_len = WL_FORZA_SHM_TOTAL_BYTES;
#elif defined(_WIN32)
        HANDLE hFile = CreateFileA(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hFile == INVALID_HANDLE_VALUE) return false;
        HANDLE hMap = CreateFileMappingA(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
        if (!hMap) { CloseHandle(hFile); return false; }
        void* ptr = MapViewOfFile(hMap, FILE_MAP_READ, 0, 0, WL_FORZA_SHM_TOTAL_BYTES);
        CloseHandle(hMap);
        CloseHandle(hFile);
        if (!ptr) return false;
        m_base = static_cast<const uint8_t*>(ptr);
        m_len = WL_FORZA_SHM_TOTAL_BYTES;
#else
        return false;
#endif
        if (std::memcmp(m_base, "WLFZ", 4) != 0 || readU32(4) != WL_FORZA_SHM_VERSION) {
            close();
            return false;
        }
        m_path = path;
        return true;
    }

    void close() {
        if (!m_base) return;
#if defined(__linux__) || defined(__unix__)
        ::munmap(const_cast<uint8_t*>(m_base), m_len);
#elif defined(_WIN32)
        UnmapViewOfFile(m_base);
#endif
        m_base = nullptr;
        m_len = 0;
        m_path.clear();
    }

    uint64_t currentGeneration() const {
        if (!m_base) return 0;
        return reinterpret_cast<const std::atomic<uint64_t>*>(m_base + 16)->load(std::memory_order_acquire);
    }

    ForzaShmHeader readHeader() const {
        ForzaShmHeader h;
        if (!m_base) return h;
        h.generation = currentGeneration();
        h.active_flags = readU32(8);
        h.driver_count = readU32(12);
        h.primary_idx = readU32(24);
        h.secondary_idx = readU32(28);
        h.udp_hz_x10 = readU32(32);
        h.game_profile = readU32(36);
        h.detected_game = readU32(40);
        h.use_imperial = readU32(108) != 0;
        h.auto_reset_seq = readU32(112);
        return h;
    }

    bool readDriver(size_t idx, ForzaDriverSlot& out) const {
        if (!m_base || idx >= WL_FORZA_MAX_DRIVERS) return false;
        const uint8_t* ptr = m_base + WL_OFFSET_DRIVERS + idx * sizeof(ForzaDriverSlot);
        const auto* seqAtom = reinterpret_cast<const std::atomic<uint64_t>*>(ptr);
        for (int attempt = 0; attempt < 8; ++attempt) {
            uint64_t s1 = seqAtom->load(std::memory_order_acquire);
            if (s1 == 0) return false;
            if (s1 & 1u) continue;
            std::memcpy(&out, ptr, sizeof(ForzaDriverSlot));
            std::atomic_thread_fence(std::memory_order_acquire);
            uint64_t s2 = seqAtom->load(std::memory_order_acquire);
            if (s1 == s2) {
                return out.active != 0;
            }
        }
        return false;
    }

    size_t readTrack(bool secondary, ForzaTrackPoint* out, size_t maxPts, float& minX, float& maxX, float& minZ, float& maxZ, bool& valid) const {
        valid = false;
        if (!m_base) return 0;
        size_t base = secondary ? WL_OFFSET_TRACK_B : WL_OFFSET_TRACK_A;
        size_t writeIdx = readU32(base) % WL_FORZA_TRACK_POINTS;
        size_t count = std::min<size_t>(readU32(base + 4), WL_FORZA_TRACK_POINTS);
        minX = readF32(base + 8);
        maxX = readF32(base + 12);
        minZ = readF32(base + 16);
        maxZ = readF32(base + 20);
        valid = readU32(base + 24) != 0;
        size_t n = std::min(count, maxPts);
        size_t start = (count < WL_FORZA_TRACK_POINTS) ? (count - n) : ((writeIdx + WL_FORZA_TRACK_POINTS - n) % WL_FORZA_TRACK_POINTS);
        for (size_t i = 0; i < n; ++i) {
            size_t slot = (start + i) % WL_FORZA_TRACK_POINTS;
            std::memcpy(&out[i], m_base + base + 32 + slot * sizeof(ForzaTrackPoint), sizeof(ForzaTrackPoint));
        }
        return n;
    }

    size_t readTrace(ForzaTracePoint* out, size_t maxPts) const {
        if (!m_base) return 0;
        size_t base = WL_OFFSET_TRACE;
        size_t writeIdx = readU32(base) % WL_FORZA_TRACE_POINTS;
        size_t count = std::min<size_t>(readU32(base + 4), WL_FORZA_TRACE_POINTS);
        size_t n = std::min(count, maxPts);
        size_t start = (count < WL_FORZA_TRACE_POINTS) ? (count - n) : ((writeIdx + WL_FORZA_TRACE_POINTS - n) % WL_FORZA_TRACE_POINTS);
        for (size_t i = 0; i < n; ++i) {
            size_t slot = (start + i) % WL_FORZA_TRACE_POINTS;
            std::memcpy(&out[i], m_base + base + 32 + slot * sizeof(ForzaTracePoint), sizeof(ForzaTracePoint));
        }
        return n;
    }

    size_t readGTrail(ForzaGPoint* out, size_t maxPts) const {
        if (!m_base) return 0;
        size_t base = WL_OFFSET_G_TRAIL;
        size_t writeIdx = readU32(base) % WL_FORZA_G_TRAIL_POINTS;
        size_t count = std::min<size_t>(readU32(base + 4), WL_FORZA_G_TRAIL_POINTS);
        size_t n = std::min(count, maxPts);
        size_t start = (count < WL_FORZA_G_TRAIL_POINTS) ? (count - n) : ((writeIdx + WL_FORZA_G_TRAIL_POINTS - n) % WL_FORZA_G_TRAIL_POINTS);
        for (size_t i = 0; i < n; ++i) {
            size_t slot = (start + i) % WL_FORZA_G_TRAIL_POINTS;
            std::memcpy(&out[i], m_base + base + 16 + slot * sizeof(ForzaGPoint), sizeof(ForzaGPoint));
        }
        return n;
    }

private:
    uint32_t readU32(size_t off) const {
        uint32_t v = 0;
        std::memcpy(&v, m_base + off, 4);
        return v;
    }
    float readF32(size_t off) const {
        float v = 0.0f;
        std::memcpy(&v, m_base + off, 4);
        return v;
    }

    const uint8_t* m_base = nullptr;
    size_t m_len = 0;
    std::string m_path;
};

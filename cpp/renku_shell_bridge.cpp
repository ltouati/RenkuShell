/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Narrow native RenkuOS C++ bridge for RenkuShell:
 * - notification_server persistent history, DND, dismiss, clear, mark-read
 * - BScreen brightness & dynamic dlsym Night Shift color temperature LUT
 * - BMediaRoster master audio mixer gain & mute
 * - ACPI battery status (/dev/power/acpi_battery)
 * - Active network interface & IPv4 via SIOCGIFCONF
 * - BRoster Bluetooth / MediaPlayer status & control
 * - BDeskbar tray replicant installation / removal
 */

#include <Application.h>
#include <Bitmap.h>
#include <Clipboard.h>
#include <DataIO.h>
#include <Deskbar.h>
#include <Directory.h>
#include <Drivers.h>
#include <Entry.h>
#include <File.h>
#include <FindDirectory.h>
#include <InterfaceDefs.h>
#include <Looper.h>
#include <MediaAddOn.h>
#include <MediaDefs.h>
#include <MediaFile.h>
#include <MediaFormats.h>
#include <MediaNode.h>
#include <MediaRoster.h>
#include <MediaTrack.h>
#include <Message.h>
#include <Messenger.h>
#include <NetworkAddress.h>
#include <NetworkDevice.h>
#include <NetworkInterface.h>
#include <NetworkNotifications.h>
#include <NetworkRoster.h>
#include <NodeInfo.h>
#include <NodeMonitor.h>
#include <Notification.h>
#include <OS.h>
#include <ParameterWeb.h>
#include <Path.h>
#include <Roster.h>
#include <Screen.h>
#include <String.h>
#include <SupportDefs.h>

#include <bluetooth/DeviceClass.h>
#include <bluetooth/DiscoveryAgent.h>
#include <bluetooth/DiscoveryListener.h>
#include <bluetooth/LocalDevice.h>
#include <bluetooth/RemoteDevice.h>
#include <bluetooth/bdaddrUtils.h>

#include <arpa/inet.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <net/if.h>
#include <netinet/in.h>
#include <poll.h>
#include <pwd.h>
#include <shadow.h>
#include <image.h>
#include <signal.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/sockio.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <new>
#include <string>
#include <vector>

namespace {

static const char* kNotificationServerSig = "application/x-vnd.Haiku-notification_server";
static const char* kBluetoothServerSig = "application/x-vnd.Haiku-bluetooth_server";
static const char* kMediaPlayerSig = "application/x-vnd.Haiku-MediaPlayer";
static const char* kTrayItemName = "RenkuShellTray";

static const uint32 kNotifGetHistory = 'nghi';
static const uint32 kNotifDismissEntry = 'ndis';
static const uint32 kNotifClearHistory = 'nclr';
static const uint32 kNotifMarkRead = 'nmrd';
static const uint32 kNotifGetDnd = 'ngdn';
static const uint32 kNotifSetDnd = 'nsdn';
static const uint32 kNotifSetAppMuted = 'nmta';
static const uint32 kNotifSubscribe = 'nsub';
static const uint32 kNotifUnsubscribe = 'nuns';
static const uint32 kNotifStateChanged = 'nsch';

static const bigtime_t kIpcTimeout = 500000; // 500 ms

// ACPI battery ioctls (matches headers/private/device/power_managment.h)
enum {
	kIoctlIdentifyDevice = B_DEVICE_OP_CODES_END + 20001,
	kIoctlGetBatteryInfo,
	kIoctlGetExtendedBatteryInfo,
};

static const uint32 kBatteryDischarging = 0x01;
static const uint32 kBatteryCharging = 0x02;

static bool
read_acpi_ac_online(bool* outOnline)
{
	BDirectory dir("/dev/power/acpi_ac");
	BEntry entry;
	if (dir.InitCheck() != B_OK || dir.GetNextEntry(&entry) != B_OK)
		return false;
	BPath path;
	if (entry.GetPath(&path) != B_OK)
		return false;
	int fd = open(path.Path(), O_RDONLY);
	if (fd < 0)
		return false;
	uint8_t statusByte = 0;
	ssize_t n = read(fd, &statusByte, 1);
	close(fd);
	if (n != 1)
		return false;
	if (outOnline != nullptr)
		*outOnline = (statusByte != 0);
	return true;
}

struct AcpiBatteryInfo {
	uint32 state;
	uint32 current_rate;
	uint32 capacity;
	uint32 voltage;
};

struct AcpiExtendedBatteryInfo {
	uint32 power_unit;
	uint32 design_capacity;
	uint32 last_full_charge;
	uint32 technology;
	uint32 design_voltage;
	uint32 design_capacity_warning;
	uint32 design_capacity_low;
	uint32 capacity_granularity_1;
	uint32 capacity_granularity_2;
	char   model_number[32];
	char   serial_number[32];
	char   type[32];
	char   oem_info[32];
	uint16 revision;
	uint32 cycles;
	uint32 accuracy;
	uint32 max_sampling_time;
	uint32 min_sampling_time;
	uint32 max_average_interval;
	uint32 min_average_interval;
	uint32 swapping_capability;
};

static void
copy_str(char* dst, size_t cap, const char* src)
{
	if (dst == nullptr || cap == 0)
		return;
	if (src == nullptr) {
		dst[0] = '\0';
		return;
	}
	strlcpy(dst, src, cap);
}

struct MixerControls {
	BParameterWeb*        web = nullptr;
	BContinuousParameter* gain = nullptr;
	BParameter*           mute = nullptr;
	char                  nodeName[64] = {};

	~MixerControls()
	{
		delete web;
	}

	bool Open()
	{
		status_t err = B_OK;
		BMediaRoster* roster = BMediaRoster::Roster(&err);
		if (roster == nullptr || err != B_OK)
			return false;

		media_node mixer;
		if (roster->GetAudioMixer(&mixer) != B_OK)
			return false;

		BParameterWeb* w = nullptr;
		status_t st = roster->GetParameterWebFor(mixer, &w);
		roster->ReleaseNode(mixer);
		if (st != B_OK || w == nullptr)
			return false;

		web = w;
		for (int32 i = 0; i < 256; ++i) {
			BParameter* param = web->ParameterAt(i);
			if (param == nullptr)
				break;
			const char* kind = param->Kind();
			if (kind == nullptr)
				continue;
			if (mute == nullptr && std::strcmp(kind, B_MUTE) == 0)
				mute = param;
			if (gain == nullptr && std::strcmp(kind, B_MASTER_GAIN) == 0)
				gain = dynamic_cast<BContinuousParameter*>(param);
			if (gain != nullptr && mute != nullptr)
				break;
		}

		// Friendly output device name (e.g. HDA / USB Audio / Bluetooth A2DP)
		media_node outNode;
		if (roster->GetAudioOutput(&outNode) == B_OK) {
			live_node_info liveInfo;
			if (roster->GetLiveNodeInfo(outNode, &liveInfo) == B_OK)
				copy_str(nodeName, sizeof(nodeName), liveInfo.name);
			roster->ReleaseNode(outNode);
		}
		return gain != nullptr;
	}
};

struct MediaTrackInfo {
	bool    playing = false;
	char    title[96] = {};
	char    author[96] = {};
	char    album[96] = {};
	char    uri[512] = {};
	int64_t position_us = 0;
	int64_t duration_us = 0;
};

static bool
get_track_string_prop(BMessenger& player, int32 winIdx, const char* prop,
	char* out, size_t cap)
{
	if (out == nullptr || cap == 0)
		return false;
	BMessage req(B_GET_PROPERTY);
	req.AddSpecifier(prop);
	req.AddSpecifier("CurrentTrack");
	req.AddSpecifier("Window", winIdx);
	BMessage reply;
	const char* val = nullptr;
	if (player.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK
		&& reply.FindString("result", &val) == B_OK
		&& val != nullptr && val[0] != '\0') {
		copy_str(out, cap, val);
		return true;
	}
	return false;
}

static bool
is_placeholder_meta(const char* s)
{
	return s == nullptr || s[0] == '\0'
		|| std::strcmp(s, "<untitled>") == 0
		|| std::strcmp(s, "<unknown>") == 0
		|| std::strcmp(s, "MediaPlayer") == 0;
}

static bool
find_media_player_window(BMessenger& player, int32* outIndex,
	MediaTrackInfo* outInfo)
{
	if (!player.IsValid())
		return false;

	// Determine total MediaPlayer window count (capped at 32) so multi-window
	// playback sessions (each MainWin also spawns Playlist/Settings windows)
	// are fully scanned without wasting IPC calls.
	int32 winCount = 16;
	{
		BMessage cReq(B_COUNT_PROPERTIES);
		cReq.AddSpecifier("Window");
		BMessage cReply;
		int32 cnt = 0;
		if (player.SendMessage(&cReq, &cReply, kIpcTimeout, kIpcTimeout) == B_OK
			&& cReply.FindInt32("result", &cnt) == B_OK && cnt > 0) {
			winCount = std::min<int32>(cnt, 32);
		}
	}

	int32 bestIdx = -1;
	int32 bestScore = -1;
	bool bestPlaying = false;
	char bestUri[512] = {};

	for (int32 i = 0; i < winCount; ++i) {
		BMessage req(B_GET_PROPERTY);
		req.AddSpecifier("IsPlaying");
		req.AddSpecifier("Window", i);
		BMessage reply;
		bool playing = false;
		if (player.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) != B_OK
			|| reply.FindBool("result", &playing) != B_OK) {
			continue; // Not a MainWin (Playlist / Settings / Info window)
		}

		bool active = false;
		{
			BMessage aReq(B_GET_PROPERTY);
			aReq.AddSpecifier("Active");
			aReq.AddSpecifier("Window", i);
			BMessage aReply;
			if (player.SendMessage(&aReq, &aReply, kIpcTimeout, kIpcTimeout) == B_OK)
				aReply.FindBool("result", &active);
		}

		char candUri[512] = {};
		bool hasUri = get_track_string_prop(player, i, "URI", candUri, sizeof(candUri));

		// Priority: actively playing (+100) > active window (+20) > has loaded
		// track (+4). Ties (>=) prefer the most recently opened MainWin (higher i),
		// which matters when Control Center itself steals focus on open.
		int32 score = (playing ? 100 : 0) + (active ? 20 : 0) + (hasUri ? 4 : 0);
		if (score >= bestScore) {
			bestScore = score;
			bestIdx = i;
			bestPlaying = playing;
			copy_str(bestUri, sizeof(bestUri), candUri);
		}
	}

	if (bestIdx < 0)
		return false;

	if (outIndex != nullptr)
		*outIndex = bestIdx;

	if (outInfo != nullptr) {
		outInfo->playing = bestPlaying;
		copy_str(outInfo->uri, sizeof(outInfo->uri), bestUri);

		// CurrentTrack Title / Author / Album
		char trackTitle[96] = {};
		if (get_track_string_prop(player, bestIdx, "Title", trackTitle, sizeof(trackTitle))
			&& !is_placeholder_meta(trackTitle)) {
			copy_str(outInfo->title, sizeof(outInfo->title), trackTitle);
		} else {
			BMessage tReq(B_GET_PROPERTY);
			tReq.AddSpecifier("Title");
			tReq.AddSpecifier("Window", bestIdx);
			BMessage tReply;
			const char* winTitle = nullptr;
			if (player.SendMessage(&tReq, &tReply, kIpcTimeout, kIpcTimeout) == B_OK
				&& tReply.FindString("result", &winTitle) == B_OK
				&& !is_placeholder_meta(winTitle)) {
				copy_str(outInfo->title, sizeof(outInfo->title), winTitle);
			}
		}

		char author[96] = {};
		if (get_track_string_prop(player, bestIdx, "Author", author, sizeof(author))
			&& !is_placeholder_meta(author)) {
			copy_str(outInfo->author, sizeof(outInfo->author), author);
		}

		char album[96] = {};
		if (get_track_string_prop(player, bestIdx, "Album", album, sizeof(album))
			&& !is_placeholder_meta(album)) {
			copy_str(outInfo->album, sizeof(outInfo->album), album);
		}

		BMessage pReq(B_GET_PROPERTY);
		pReq.AddSpecifier("Position");
		pReq.AddSpecifier("Window", bestIdx);
		BMessage pReply;
		int64 pos = 0;
		if (player.SendMessage(&pReq, &pReply, kIpcTimeout, kIpcTimeout) == B_OK
			&& pReply.FindInt64("result", &pos) == B_OK && pos > 0) {
			outInfo->position_us = pos;
		}

		BMessage dReq(B_GET_PROPERTY);
		dReq.AddSpecifier("Duration");
		dReq.AddSpecifier("CurrentTrack");
		dReq.AddSpecifier("Window", bestIdx);
		BMessage dReply;
		int64 dur = 0;
		if (player.SendMessage(&dReq, &dReply, kIpcTimeout, kIpcTimeout) == B_OK
			&& dReply.FindInt64("result", &dur) == B_OK && dur > 0) {
			outInfo->duration_us = dur;
		}
	}
	return true;
}

static bool
find_primary_wireless_device(char* outName, size_t cap)
{
	if (outName == nullptr || cap == 0)
		return false;
	outName[0] = '\0';

	BNetworkRoster& roster = BNetworkRoster::Default();
	BNetworkInterface iface;
	uint32 cookie = 0;
	while (roster.GetNextInterface(&cookie, iface) == B_OK) {
		if ((iface.Flags() & IFF_LOOPBACK) != 0)
			continue;
		const char* name = iface.Name();
		if (name == nullptr || name[0] == '\0')
			continue;
		BNetworkDevice dev(name);
		if (dev.IsWireless()) {
			copy_str(outName, cap, name);
			return true;
		}
	}
	return false;
}

static std::mutex gBtLocalMutex;
static Bluetooth::LocalDevice* gBtLocalDevice = nullptr;

static status_t
send_quit_bounded(const BMessenger& target)
{
	BMessage quitMsg(B_QUIT_REQUESTED);
	return target.SendMessage(&quitMsg, static_cast<BHandler*>(nullptr), kIpcTimeout);
}

// Must be called with gBtLocalMutex held.
// Note: Bluetooth::LocalDevice has a private destructor (singleton owned by libbluetooth).
static Bluetooth::LocalDevice*
acquire_bt_local_device_locked(void)
{
	if (be_roster == nullptr || !be_roster->IsRunning(kBluetoothServerSig)) {
		gBtLocalDevice = nullptr;
		return nullptr;
	}
	if (gBtLocalDevice == nullptr) {
		if (Bluetooth::LocalDevice::GetLocalDeviceCount() > 0)
			gBtLocalDevice = Bluetooth::LocalDevice::GetLocalDevice();
	}
	return gBtLocalDevice;
}

static std::atomic<uint64_t> gTmpCounter{0};

static bool
atomic_write_bytes_private(const char* targetPath, const void* data, size_t len)
{
	if (targetPath == nullptr || targetPath[0] == '\0'
		|| (data == nullptr && len > 0)) {
		return false;
	}
	struct stat dstSt = {};
	if (lstat(targetPath, &dstSt) == 0 && S_ISLNK(dstSt.st_mode))
		return false;

	int fd = -1;
	BString tmpPath;
	for (int attempt = 0; attempt < 32; ++attempt) {
		uint64_t seq = gTmpCounter.fetch_add(1, std::memory_order_relaxed);
		tmpPath.SetToFormat("%s.tmp.%d.%llu", targetPath,
			static_cast<int>(getpid()),
			static_cast<unsigned long long>(seq));
		fd = open(tmpPath.String(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
		if (fd >= 0)
			break;
		if (errno != EEXIST)
			return false;
	}
	if (fd < 0)
		return false;

	const uint8_t* ptr = static_cast<const uint8_t*>(data);
	size_t left = len;
	while (left > 0) {
		ssize_t n = write(fd, ptr, left);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			close(fd);
			unlink(tmpPath.String());
			return false;
		}
		ptr += static_cast<size_t>(n);
		left -= static_cast<size_t>(n);
	}
	if (fsync(fd) != 0) {
		close(fd);
		unlink(tmpPath.String());
		return false;
	}
	if (close(fd) != 0) {
		unlink(tmpPath.String());
		return false;
	}
	std::memset(&dstSt, 0, sizeof(dstSt));
	if (lstat(targetPath, &dstSt) == 0 && S_ISLNK(dstSt.st_mode)) {
		unlink(tmpPath.String());
		return false;
	}
	if (rename(tmpPath.String(), targetPath) != 0) {
		unlink(tmpPath.String());
		return false;
	}
	return true;
}

static bool
read_bmessage_nofollow(const char* path, BMessage& outMsg, bool* outMissing)
{
	static const size_t kMaxSettingsBytes = 4U * 1024U * 1024U;
	if (outMissing != nullptr)
		*outMissing = false;
	if (path == nullptr || path[0] == '\0')
		return false;

	int fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	if (fd < 0) {
		if (errno == ENOENT) {
			if (outMissing != nullptr)
				*outMissing = true;
			return true;
		}
		return false;
	}

	struct stat st = {};
	if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)
		|| st.st_size < 0 || static_cast<uint64_t>(st.st_size) > kMaxSettingsBytes) {
		close(fd);
		return false;
	}

	std::vector<uint8_t> buf;
	buf.reserve(static_cast<size_t>(st.st_size));
	uint8_t chunk[8192];
	for (;;) {
		ssize_t n = read(fd, chunk, sizeof(chunk));
		if (n > 0) {
			if (buf.size() + static_cast<size_t>(n) > kMaxSettingsBytes) {
				close(fd);
				return false;
			}
			buf.insert(buf.end(), chunk, chunk + n);
		} else if (n == 0) {
			break;
		} else {
			if (errno == EINTR)
				continue;
			close(fd);
			return false;
		}
	}
	close(fd);

	if (buf.empty())
		return true;

	BMemoryIO mem(buf.data(), buf.size());
	return outMsg.Unflatten(&mem) == B_OK;
}

static bool
atomic_write_bmessage_private(const char* targetPath, const BMessage& msg)
{
	ssize_t flatSize = msg.FlattenedSize();
	if (flatSize <= 0 || flatSize > 4 * 1024 * 1024)
		return false;
	std::unique_ptr<char[]> buf(new (std::nothrow) char[static_cast<size_t>(flatSize)]);
	if (!buf)
		return false;
	if (msg.Flatten(buf.get(), flatSize) != B_OK)
		return false;
	return atomic_write_bytes_private(targetPath, buf.get(), static_cast<size_t>(flatSize));
}

struct BtDiscoveredItem {
	std::string name;
	std::string addr;
	uint8_t majorClass = 0;
};

class ShellBtDiscoveryListener : public Bluetooth::DiscoveryListener {
public:
	ShellBtDiscoveryListener()
		:
		Bluetooth::DiscoveryListener()
	{
	}

	virtual ~ShellBtDiscoveryListener()
	{
		for (Bluetooth::RemoteDevice* rd : fOwned)
			delete rd;
		fOwned.clear();
	}

	void SetSem(sem_id sem)
	{
		fSem.store(sem, std::memory_order_release);
	}

	void DetachSem()
	{
		fSem.store(-1, std::memory_order_release);
	}

	void DeviceDiscovered(Bluetooth::RemoteDevice* btDevice,
		Bluetooth::DeviceClass cod) override
	{
		if (btDevice == nullptr)
			return;
		std::lock_guard<std::mutex> guard(fMutex);
		fOwned.push_back(btDevice);
		BString addr = Bluetooth::bdaddrUtils::ToString(
			btDevice->GetBluetoothAddress());
		BString name = btDevice->GetCachedFriendlyName();
		if (name.IsEmpty())
			name = addr;
		BtDiscoveredItem item;
		item.name = name.String();
		item.addr = addr.String();
		item.majorClass = cod.MajorDeviceClass();
		fItems.push_back(std::move(item));
	}

	void InquiryResponse(int /*discType*/) override
	{
		sem_id sem = fSem.load(std::memory_order_acquire);
		if (sem >= 0)
			release_sem(sem);
	}

	std::vector<BtDiscoveredItem> TakeItemsAndDetachSem()
	{
		fSem.store(-1, std::memory_order_release);
		std::lock_guard<std::mutex> guard(fMutex);
		return fItems;
	}

private:
	std::mutex fMutex;
	std::atomic<sem_id> fSem{-1};
	std::vector<BtDiscoveredItem> fItems;
	std::vector<Bluetooth::RemoteDevice*> fOwned;
};

} // namespace

extern "C" {

struct RenkuShellStatusRaw {
	uint8_t  network_kind; // 0 = unknown, 1 = ethernet, 2 = wifi
	uint8_t  wifi_connected;
	char     wifi_label[64];
	char     wifi_ssid[64];
	uint8_t  wifi_signal;
	uint8_t  wifi_signal_valid;
	char     wifi_mac[24];
	char     ipv4[48];
	uint8_t  bluetooth_running;
	float    brightness;
	uint8_t  brightness_supported;
	uint8_t  night_shift_enabled;
	uint32_t night_shift_kelvin;
	float    volume;
	uint8_t  muted;
	uint8_t  audio_available;
	char     audio_device[64];
	uint8_t  battery_present;
	uint8_t  battery_percent;
	uint8_t  battery_charging;
	uint32_t battery_capacity;
	uint32_t battery_full_charge;
	uint32_t battery_design_capacity;
	uint32_t battery_rate;
	uint32_t battery_voltage_mv;
	uint32_t battery_power_unit;
	uint8_t  keep_awake;
	uint8_t  appearance_mode;
	uint32_t display_width;
	uint32_t display_height;
	uint32_t display_refresh_hz;
	uint8_t  media_player_running;
	uint8_t  media_playing;
	char     media_title[96];
	char     media_author[96];
	char     media_album[96];
	char     media_uri[512];
	int64_t  media_position_us;
	int64_t  media_duration_us;
	uint8_t  dnd_enabled;
	int64_t  dnd_until;
	uint8_t  dark_mode;
};

#if defined(__x86_64__)
static_assert(sizeof(RenkuShellStatusRaw) == 1184,
	"RenkuShellStatusRaw size must match Rust src/bridge.rs");
static_assert(offsetof(RenkuShellStatusRaw, brightness) == 208,
	"RenkuShellStatusRaw::brightness offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, volume) == 220,
	"RenkuShellStatusRaw::volume offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, battery_capacity) == 296,
	"RenkuShellStatusRaw::battery_capacity offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, media_title) == 338,
	"RenkuShellStatusRaw::media_title offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, media_position_us) == 1144,
	"RenkuShellStatusRaw::media_position_us offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, dnd_until) == 1168,
	"RenkuShellStatusRaw::dnd_until offset mismatch");
static_assert(offsetof(RenkuShellStatusRaw, dark_mode) == 1176,
	"RenkuShellStatusRaw::dark_mode offset mismatch");
#endif

typedef void (*RenkuNotifEntryCallback)(
	int64_t id,
	int64_t timestamp,
	int32_t kind,
	const char* group,
	const char* title,
	const char* content,
	const char* source_sig,
	const char* source_name,
	const char* on_click_app,
	uint8_t read_flag,
	void* user_data);

typedef void (*RenkuMutedAppCallback)(
	const char* app_key,
	void* user_data);

int32_t
renku_shell_query_notifications(
	uint8_t* out_dnd,
	int64_t* out_dnd_until,
	int32_t* out_unread,
	RenkuNotifEntryCallback cb,
	RenkuMutedAppCallback muted_cb,
	void* user_data)
{
	if (out_dnd != nullptr)
		*out_dnd = 0;
	if (out_dnd_until != nullptr)
		*out_dnd_until = 0;
	if (out_unread != nullptr)
		*out_unread = 0;

	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;

	BMessage req(kNotifGetHistory);
	BMessage reply;
	if (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) != B_OK)
		return -2;

	bool dnd = false;
	if (reply.FindBool("dnd", &dnd) != B_OK)
		return -3; // older notification_server without history IPC

	int64 dndUntil = 0;
	reply.FindInt64("dnd_until", &dndUntil);
	int32 unread = 0;
	reply.FindInt32("unread_count", &unread);
	if (out_dnd != nullptr)
		*out_dnd = dnd ? 1 : 0;
	if (out_dnd_until != nullptr)
		*out_dnd_until = dndUntil;
	if (out_unread != nullptr)
		*out_unread = unread;

	if (muted_cb != nullptr) {
		const char* mutedApp = nullptr;
		for (int32 i = 0; i < 128 && reply.FindString("muted_app", i, &mutedApp) == B_OK; ++i) {
			if (mutedApp != nullptr && mutedApp[0] != '\0')
				muted_cb(mutedApp, user_data);
		}
	}

	if (cb != nullptr) {
		BMessage entry;
		for (int32 i = 0; i < 256 && reply.FindMessage("entry", i, &entry) == B_OK; ++i) {
			int64 id = 0;
			int64 ts = 0;
			int32 type = 0;
			bool read = false;
			const char* group = "";
			const char* title = "";
			const char* content = "";
			const char* sig = "";
			const char* name = "";
			const char* app = "";

			entry.FindInt64("id", &id);
			entry.FindInt64("timestamp", &ts);
			entry.FindInt32("type", &type);
			entry.FindString("group", &group);
			entry.FindString("title", &title);
			entry.FindString("content", &content);
			entry.FindString("source_sig", &sig);
			entry.FindString("source_name", &name);
			entry.FindString("on_click_app", &app);
			entry.FindBool("read", &read);

			cb(id, ts, type, group, title, content, sig, name, app,
				read ? 1 : 0, user_data);
		}
	}
	return 0;
}

int32_t
renku_shell_set_dnd(uint8_t enabled, int64_t dnd_until)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;

	BMessage req(kNotifSetDnd);
	req.AddBool("dnd", enabled != 0);
	if (enabled != 0 && dnd_until > 0)
		req.AddInt64("dnd_until", dnd_until);
	BMessage reply;
	if (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) != B_OK)
		return -2;
	return 0;
}

int32_t
renku_shell_set_app_muted(const char* app_key, uint8_t muted, uint8_t dismiss_existing)
{
	if (app_key == nullptr || app_key[0] == '\0')
		return -1;
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -2;
	BMessage req(kNotifSetAppMuted);
	req.AddString("app", app_key);
	req.AddBool("muted", muted != 0);
	if (dismiss_existing != 0)
		req.AddBool("dismiss_existing", true);
	BMessage reply;
	return (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK)
		? 0 : -3;
}

int32_t
renku_shell_local_hm(uint8_t* out_hour, uint8_t* out_min)
{
	time_t now = time(nullptr);
	struct tm lt = {};
	if (localtime_r(&now, &lt) == nullptr)
		return -1;
	if (out_hour != nullptr)
		*out_hour = static_cast<uint8_t>(lt.tm_hour);
	if (out_min != nullptr)
		*out_min = static_cast<uint8_t>(lt.tm_min);
	return 0;
}

int32_t
renku_shell_local_datetime(int32_t* out_year, uint8_t* out_month,
	uint8_t* out_day, uint8_t* out_wday, uint8_t* out_hour, uint8_t* out_min)
{
	time_t now = time(nullptr);
	struct tm lt = {};
	if (localtime_r(&now, &lt) == nullptr)
		return -1;
	if (out_year != nullptr)
		*out_year = static_cast<int32_t>(lt.tm_year + 1900);
	if (out_month != nullptr)
		*out_month = static_cast<uint8_t>(lt.tm_mon + 1);
	if (out_day != nullptr)
		*out_day = static_cast<uint8_t>(lt.tm_mday);
	if (out_wday != nullptr)
		*out_wday = static_cast<uint8_t>(lt.tm_wday);
	if (out_hour != nullptr)
		*out_hour = static_cast<uint8_t>(lt.tm_hour);
	if (out_min != nullptr)
		*out_min = static_cast<uint8_t>(lt.tm_min);
	return 0;
}

int32_t
renku_shell_launch_app_sig(const char* sig)
{
	if (sig == nullptr || sig[0] == '\0' || be_roster == nullptr)
		return -1;
	team_id team = be_roster->TeamFor(sig);
	if (team >= 0)
		return (be_roster->ActivateApp(team) == B_OK) ? 0 : -2;
	status_t st = be_roster->Launch(sig);
	return (st == B_OK || st == B_ALREADY_RUNNING) ? 0 : -3;
}

static int32_t
load_entry_ref_icon_bgra(const entry_ref* ref, uint32_t dim, uint8_t* out_bgra)
{
	if (ref == nullptr || out_bgra == nullptr || dim < 16 || dim > 128)
		return -1;
	BBitmap bmp(BRect(0, 0, static_cast<float>(dim - 1), static_cast<float>(dim - 1)),
		B_BITMAP_NO_SERVER_LINK, B_RGBA32);
	if (bmp.InitCheck() != B_OK)
		return -3;
	void* bits = bmp.Bits();
	int32 bitsLen = bmp.BitsLength();
	if (bits == nullptr || bitsLen <= 0)
		return -3;
	std::memset(bits, 0, static_cast<size_t>(bitsLen));
	if (BNodeInfo::GetTrackerIcon(ref, &bmp, static_cast<icon_size>(dim)) != B_OK)
		return -4;

	const uint8_t* src = static_cast<const uint8_t*>(bmp.Bits());
	int32 bpr = bmp.BytesPerRow();
	if (src == nullptr || bpr < static_cast<int32>(dim * 4)
		|| static_cast<size_t>(bitsLen) < static_cast<size_t>(dim) * static_cast<size_t>(bpr)) {
		return -5;
	}
	for (uint32_t y = 0; y < dim; ++y) {
		std::memcpy(out_bgra + static_cast<size_t>(y) * dim * 4,
			src + static_cast<size_t>(y) * bpr,
			static_cast<size_t>(dim) * 4);
	}
	return 0;
}

int32_t
renku_shell_load_app_icon_bgra(const char* sig, uint32_t dim, uint8_t* out_bgra)
{
	if (sig == nullptr || sig[0] == '\0' || out_bgra == nullptr
		|| dim < 16 || dim > 128 || be_roster == nullptr) {
		return -1;
	}
	entry_ref ref;
	if (be_roster->FindApp(sig, &ref) != B_OK)
		return -2;
	return load_entry_ref_icon_bgra(&ref, dim, out_bgra);
}

int32_t
renku_shell_load_path_icon_bgra(const char* path, uint32_t dim, uint8_t* out_bgra)
{
	if (path == nullptr || path[0] != '/' || out_bgra == nullptr
		|| dim < 16 || dim > 128) {
		return -1;
	}
	BEntry entry(path, false);
	entry_ref ref;
	if (entry.InitCheck() != B_OK || !entry.Exists() || entry.GetRef(&ref) != B_OK)
		return -2;
	return load_entry_ref_icon_bgra(&ref, dim, out_bgra);
}

int32_t
renku_shell_signal_venus_reload(void)
{
	int dir_fd = open("/var/run/venus",
		O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
	if (dir_fd < 0)
		return -1;
	struct stat dst;
	if (fstat(dir_fd, &dst) != 0 || !S_ISDIR(dst.st_mode)
		|| dst.st_uid != 0 || (dst.st_mode & 0022) != 0) {
		close(dir_fd);
		return -1;
	}
	// Only signal gpu_microvm if capture_state.json is present: older
	// gpu_microvm (< 0.1.55) does not install a SIGHUP handler and would
	// terminate on SIGHUP (blanking the display).
	struct stat cst;
	if (fstatat(dir_fd, "capture_state.json", &cst, AT_SYMLINK_NOFOLLOW) != 0
		|| !S_ISREG(cst.st_mode) || cst.st_uid != 0) {
		close(dir_fd);
		return -10;
	}
	int fd = openat(dir_fd, "gpu_microvm.pid",
		O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	close(dir_fd);
	if (fd < 0)
		return -2;
	struct stat pst;
	if (fstat(fd, &pst) != 0 || !S_ISREG(pst.st_mode)
		|| pst.st_uid != 0 || (pst.st_mode & 0022) != 0
		|| pst.st_size <= 0 || pst.st_size > 32) {
		close(fd);
		return -3;
	}
	char buf[40];
	ssize_t n = 0;
	do {
		n = read(fd, buf, sizeof(buf) - 1);
	} while (n < 0 && errno == EINTR);
	if (n <= 0) {
		close(fd);
		return -4;
	}
	buf[n] = '\0';

	if (buf[0] < '0' || buf[0] > '9') {
		close(fd);
		return -5;
	}
	char* endp = nullptr;
	errno = 0;
	long pid = std::strtol(buf, &endp, 10);
	if (errno != 0 || endp == buf || pid <= 1 || pid > 0x7fffffffL
		|| (*endp != '\0' && *endp != '\n' && *endp != '\r')) {
		close(fd);
		return -5;
	}

	// Verify gpu_microvm's PidFileGuard still holds the exclusive write lock
	// so a stale PID file can never target a recycled PID.
	struct flock fl;
	std::memset(&fl, 0, sizeof(fl));
	fl.l_type = F_WRLCK;
	fl.l_whence = SEEK_SET;
	fl.l_start = 0;
	fl.l_len = 0;
	bool lock_ok = (fcntl(fd, F_GETLK, &fl) == 0
		&& fl.l_type == F_WRLCK
		&& fl.l_pid == static_cast<pid_t>(pid));
	close(fd);
	if (!lock_ok)
		return -6;

	// Verify target team is root-owned and its app image is an exact installed
	// gpu_microvm binary path.
	team_info ti;
	if (get_team_info(static_cast<team_id>(pid), &ti) != B_OK || ti.uid != 0)
		return -7;
	int32 cookie = 0;
	image_info img;
	bool is_microvm = false;
	while (get_next_image_info(static_cast<team_id>(pid), &cookie, &img) == B_OK) {
		if (img.type == B_APP_IMAGE) {
			is_microvm = (std::strcmp(img.name, "/boot/system/bin/gpu_microvm") == 0)
				|| (std::strcmp(img.name, "/boot/system/non-packaged/bin/gpu_microvm") == 0);
			break;
		}
	}
	if (!is_microvm)
		return -8;

	return (kill(static_cast<pid_t>(pid), SIGHUP) == 0) ? 0 : -9;
}

namespace {

static const uint32_t kEvPower = 1u << 0;
static const uint32_t kEvNetwork = 1u << 1;
static const uint32_t kEvAudio = 1u << 2;
static const uint32_t kEvApps = 1u << 3;
static const uint32_t kEvNotifications = 1u << 4;
static const uint32_t kEvWidgets = 1u << 5;

static std::mutex gWatcherMutex;
static std::atomic<uint64_t> gNotifObsGen{0};
static std::atomic<uint32_t> gWatcherEvents{0};

class ShellSystemWatcherLooper : public BLooper {
public:
	ShellSystemWatcherLooper()
		:
		BLooper("renku_system_watcher")
	{
	}

	void MessageReceived(BMessage* msg) override
	{
		if (msg == nullptr) {
			BLooper::MessageReceived(msg);
			return;
		}
		switch (msg->what) {
			case kNotifStateChanged:
				gNotifObsGen.fetch_add(1, std::memory_order_release);
				gWatcherEvents.fetch_or(kEvNotifications, std::memory_order_release);
				return;
			case B_NETWORK_MONITOR:
				gWatcherEvents.fetch_or(kEvNetwork, std::memory_order_release);
				return;
			case B_MEDIA_NEW_PARAMETER_VALUE:
			case B_MEDIA_WEB_CHANGED:
			case B_MEDIA_DEFAULT_CHANGED:
			case B_MEDIA_NODE_CREATED:
			case B_MEDIA_NODE_DELETED:
			case B_MEDIA_SERVER_STARTED:
			case B_MEDIA_SERVER_QUIT:
				gWatcherEvents.fetch_or(kEvAudio, std::memory_order_release);
				return;
			case B_SOME_APP_LAUNCHED:
			case B_SOME_APP_QUIT:
				gWatcherEvents.fetch_or(kEvApps, std::memory_order_release);
				return;
			case B_NODE_MONITOR:
				gWatcherEvents.fetch_or(kEvWidgets | kEvPower, std::memory_order_release);
				return;
			default:
				BLooper::MessageReceived(msg);
				return;
		}
	}
};

static ShellSystemWatcherLooper* gWatcherLooper = nullptr;
static int gWatcherRefCount = 0;
static thread_id gAcWatchThread = -1;
static int gAcStopPipe[2] = { -1, -1 };

static int32
ac_watch_thread_fn(void* data)
{
	int stopReadFd = static_cast<int>(reinterpret_cast<intptr_t>(data));
	int acFd = -1;
	{
		BDirectory dir("/dev/power/acpi_ac");
		BEntry entry;
		BPath path;
		if (dir.InitCheck() == B_OK && dir.GetNextEntry(&entry) == B_OK
			&& entry.GetPath(&path) == B_OK) {
			acFd = open(path.Path(), O_RDONLY);
		}
	}
	if (acFd < 0)
		return 0;

	// Drain any initial pending state so poll() sleeps at 0% CPU until the
	// next real ACPI AC adapter plug/unplug interrupt.
	uint8_t initial = 0;
	(void)read(acFd, &initial, 1);

	for (;;) {
		struct pollfd fds[2];
		fds[0].fd = acFd;
		fds[0].events = POLLIN;
		fds[0].revents = 0;
		fds[1].fd = stopReadFd;
		fds[1].events = POLLIN;
		fds[1].revents = 0;

		int rc = poll(fds, 2, -1);
		if (rc < 0) {
			if (errno == EINTR)
				continue;
			break;
		}
		if ((fds[1].revents & (POLLIN | POLLHUP | POLLERR)) != 0)
			break;
		if ((fds[0].revents & POLLIN) != 0) {
			uint8_t statusByte = 0;
			(void)read(acFd, &statusByte, 1);
			gWatcherEvents.fetch_or(kEvPower, std::memory_order_release);
		}
		if ((fds[0].revents & (POLLHUP | POLLERR)) != 0)
			break;
	}

	close(acFd);
	return 0;
}

static void
watch_path_if_exists(const char* path, uint32 flags, const BMessenger& target)
{
	if (path == nullptr)
		return;
	BEntry entry(path, true);
	node_ref nref;
	if (entry.InitCheck() == B_OK && entry.Exists()
		&& entry.GetNodeRef(&nref) == B_OK) {
		watch_node(&nref, flags, target);
	}
}

} // namespace

int32_t
renku_shell_watcher_start(void)
{
	std::lock_guard<std::mutex> guard(gWatcherMutex);
	if (gWatcherLooper != nullptr) {
		gWatcherRefCount++;
		return 0;
	}

	auto* looper = new (std::nothrow) ShellSystemWatcherLooper();
	if (looper == nullptr)
		return -1;
	if (looper->Run() < 0) {
		delete looper;
		return -2;
	}

	BMessenger target(nullptr, looper);

	// 1. notification_server push subscription (notifications + DND changes)
	BMessenger notifServer(kNotificationServerSig);
	if (notifServer.IsValid()) {
		BMessage sub(kNotifSubscribe);
		sub.AddMessenger("target", target);
		BMessage reply;
		notifServer.SendMessage(&sub, &reply, kIpcTimeout, kIpcTimeout);
	}

	// 2. Network interface / link / WLAN push subscription
	start_watching_network(
		B_WATCH_NETWORK_INTERFACE_CHANGES
			| B_WATCH_NETWORK_LINK_CHANGES
			| B_WATCH_NETWORK_WLAN_CHANGES,
		target);

	// 3. Media roster audio volume / mute / output device push subscription
	status_t mediaErr = B_ERROR;
	BMediaRoster* roster = BMediaRoster::Roster(&mediaErr);
	if (roster != nullptr && mediaErr == B_OK) {
		// Global 1-arg StartWatching subscribes to B_MEDIA_WILDCARD (node
		// creation/deletion, default output changes, server start/quit).
		roster->StartWatching(target);
		// Parameter/web changes must be subscribed per node on the system mixer.
		media_node mixer;
		if (roster->GetAudioMixer(&mixer) == B_OK) {
			roster->StartWatching(target, mixer, B_MEDIA_NEW_PARAMETER_VALUE);
			roster->StartWatching(target, mixer, B_MEDIA_WEB_CHANGED);
			roster->ReleaseNode(mixer);
		}
	}

	// 4. BRoster application launch / quit (bluetooth_server, MediaPlayer)
	if (be_roster != nullptr)
		be_roster->StartWatching(target, B_REQUEST_LAUNCHED | B_REQUEST_QUIT);

	// 5. Filesystem watches for ScreenSaver_settings & SDK widget/rule folders
	watch_path_if_exists("/boot/home/config/settings", B_WATCH_DIRECTORY, target);
	watch_path_if_exists("/boot/home/config/settings/ScreenSaver_settings",
		B_WATCH_STAT | B_WATCH_NAME, target);
	watch_path_if_exists("/boot/home/config/non-packaged/add-ons/RenkuShell/ControlCenter",
		B_WATCH_DIRECTORY, target);
	watch_path_if_exists("/boot/home/config/non-packaged/add-ons/RenkuShell/Today",
		B_WATCH_DIRECTORY, target);
	watch_path_if_exists("/boot/home/config/non-packaged/add-ons/RenkuShell/Notifications",
		B_WATCH_DIRECTORY, target);
	watch_path_if_exists("/boot/home/config/settings/RenkuShell/notifications.d",
		B_WATCH_DIRECTORY, target);

	// 6. Instant ACPI AC adapter interrupt watcher via poll() + stop pipe
	if (pipe(gAcStopPipe) == 0) {
		thread_id tid = spawn_thread(ac_watch_thread_fn, "renku_ac_watch",
			B_LOW_PRIORITY,
			reinterpret_cast<void*>(static_cast<intptr_t>(gAcStopPipe[0])));
		if (tid >= 0) {
			if (resume_thread(tid) == B_OK) {
				gAcWatchThread = tid;
			} else {
				kill_thread(tid);
				close(gAcStopPipe[0]);
				close(gAcStopPipe[1]);
				gAcStopPipe[0] = -1;
				gAcStopPipe[1] = -1;
			}
		} else {
			close(gAcStopPipe[0]);
			close(gAcStopPipe[1]);
			gAcStopPipe[0] = -1;
			gAcStopPipe[1] = -1;
		}
	}

	gWatcherLooper = looper;
	gWatcherRefCount = 1;
	return 0;
}

uint32_t
renku_shell_watcher_take_events(void)
{
	return gWatcherEvents.exchange(0, std::memory_order_acq_rel);
}

int32_t
renku_shell_watcher_stop(void)
{
	std::lock_guard<std::mutex> guard(gWatcherMutex);
	if (gWatcherLooper == nullptr)
		return 0;
	if (--gWatcherRefCount > 0)
		return 0;

	if (gAcWatchThread >= 0) {
		if (gAcStopPipe[1] >= 0) {
			uint8_t wake = 1;
			(void)write(gAcStopPipe[1], &wake, 1);
		}
		status_t exitCode = B_OK;
		while (wait_for_thread(gAcWatchThread, &exitCode) == B_INTERRUPTED) {
		}
		gAcWatchThread = -1;
	}
	if (gAcStopPipe[0] >= 0) {
		close(gAcStopPipe[0]);
		gAcStopPipe[0] = -1;
	}
	if (gAcStopPipe[1] >= 0) {
		close(gAcStopPipe[1]);
		gAcStopPipe[1] = -1;
	}

	BMessenger target(nullptr, gWatcherLooper);
	BMessenger notifServer(kNotificationServerSig);
	if (notifServer.IsValid()) {
		BMessage unsub(kNotifUnsubscribe);
		unsub.AddMessenger("target", target);
		notifServer.SendMessage(&unsub, static_cast<BHandler*>(nullptr), kIpcTimeout);
	}
	stop_watching_network(target);
	BMediaRoster* roster = BMediaRoster::CurrentRoster();
	if (roster != nullptr)
		roster->StopWatching(target);
	if (be_roster != nullptr)
		be_roster->StopWatching(target);
	stop_watching(target);

	thread_id looperTid = gWatcherLooper->Thread();
	if (gWatcherLooper->Lock()) {
		gWatcherLooper->Quit();
	} else {
		send_quit_bounded(BMessenger(nullptr, gWatcherLooper));
	}
	if (looperTid >= 0 && looperTid != find_thread(nullptr)) {
		status_t exitCode = B_OK;
		while (wait_for_thread(looperTid, &exitCode) == B_INTERRUPTED) {
		}
	}
	gWatcherLooper = nullptr;
	gWatcherEvents.store(0, std::memory_order_relaxed);
	return 0;
}

int32_t
renku_shell_notif_observer_start(void)
{
	return renku_shell_watcher_start();
}

uint64_t
renku_shell_notif_observer_generation(void)
{
	return gNotifObsGen.load(std::memory_order_acquire);
}

int32_t
renku_shell_notif_observer_stop(void)
{
	return renku_shell_watcher_stop();
}

int32_t
renku_shell_dismiss_notification(int64_t id)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;
	BMessage req(kNotifDismissEntry);
	req.AddInt64("id", id);
	BMessage reply;
	return (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK)
		? 0 : -2;
}

int32_t
renku_shell_dismiss_group(const char* group)
{
	if (group == nullptr || group[0] == '\0')
		return -1;
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;
	BMessage req(kNotifDismissEntry);
	req.AddString("group", group);
	BMessage reply;
	return (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK)
		? 0 : -2;
}

int32_t
renku_shell_clear_notifications(void)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;
	BMessage req(kNotifClearHistory);
	BMessage reply;
	return (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK)
		? 0 : -2;
}

int32_t
renku_shell_mark_notifications_read(void)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;
	BMessage req(kNotifMarkRead);
	BMessage reply;
	return (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK)
		? 0 : -2;
}

int32_t
renku_shell_send_test_notification(const char* group, const char* title,
	const char* content)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;

	const char* g = (group != nullptr && group[0] != '\0') ? group : "RenkuOS";
	const char* t = (title != nullptr && title[0] != '\0') ? title : "Test Notification";
	const char* c = (content != nullptr && content[0] != '\0')
		? content : "Notification Center is active.";

	// Send the archived BNotification wire message directly so CLI tools
	// without a BApplication/app_server session work cleanly.
	BMessage msg('nssm');
	msg.AddString("class", "BNotification");
	msg.AddString("_appname", g);
	msg.AddString("_signature", "application/x-vnd.RenkuOS-Shell");
	msg.AddInt32("_type", static_cast<int32>(B_INFORMATION_NOTIFICATION));
	msg.AddString("_group", g);
	msg.AddString("_title", t);
	msg.AddString("_content", c);
	return (server.SendMessage(&msg, static_cast<BHandler*>(nullptr), kIpcTimeout) == B_OK)
		? 0 : -2;
}

int32_t
renku_shell_set_brightness(float value)
{
	if (!std::isfinite(value) || value < 0.05f)
		value = 0.05f;
	if (value > 1.0f)
		value = 1.0f;
	BScreen screen(B_MAIN_SCREEN_ID);
	if (!screen.IsValid())
		return -1;
	return (screen.SetBrightness(value) == B_OK) ? 0 : -2;
}

int32_t
renku_shell_set_night_shift(uint8_t enabled, uint32_t kelvin)
{
	if (kelvin < 2000U)
		kelvin = 2000U;
	if (kelvin > 6500U)
		kelvin = 6500U;
	typedef status_t (*SetNightShiftFn)(bool, uint32);
	// C++11 thread-safe function-local static (uses __cxa_guard_acquire, avoiding
	// libstdc++ std::call_once TLS R_X86_64_TPOFF64 relocations unsupported by
	// Haiku's x86_64 runtime_loader).
	static const SetNightShiftFn fn = reinterpret_cast<SetNightShiftFn>(
		dlsym(RTLD_DEFAULT, "_Z18set_ui_night_shiftbj"));
	if (fn == nullptr)
		return -1;
	return (fn(enabled != 0, kelvin) == B_OK) ? 0 : -2;
}

int32_t
renku_shell_set_appearance_mode(uint8_t mode)
{
	if (mode > 2)
		return -1;
	typedef status_t (*SetModeFn)(int32);
	static const SetModeFn fn = reinterpret_cast<SetModeFn>(
		dlsym(RTLD_DEFAULT, "_Z22set_ui_appearance_mode15appearance_mode"));
	if (fn == nullptr)
		return -1;
	BApplication* tempApp = nullptr;
	if (be_app == nullptr) {
		tempApp = new (std::nothrow) BApplication("application/x-vnd.RenkuOS-Shell-CLI");
		if (tempApp == nullptr || tempApp->InitCheck() != B_OK) {
			delete tempApp;
			return -3;
		}
	}
	status_t st = fn(static_cast<int32>(mode));
	delete tempApp;
	return (st == B_OK) ? 0 : -2;
}

int32_t
renku_shell_set_accent_color(uint32_t rgb)
{
	typedef status_t (*SetAccentFn)(rgb_color);
	static const SetAccentFn fn = reinterpret_cast<SetAccentFn>(
		dlsym(RTLD_DEFAULT, "_Z19set_ui_accent_color9rgb_color"));
	if (fn == nullptr)
		return -1;
	rgb_color c;
	c.red = static_cast<uint8>((rgb >> 16) & 0xff);
	c.green = static_cast<uint8>((rgb >> 8) & 0xff);
	c.blue = static_cast<uint8>(rgb & 0xff);
	c.alpha = 255;
	return (fn(c) == B_OK) ? 0 : -2;
}

static bool
keep_awake_sidecar_path(BPath& outPath)
{
	if (find_directory(B_USER_SETTINGS_DIRECTORY, &outPath) != B_OK)
		return false;
	outPath.Append("RenkuShell");
	create_directory(outPath.Path(), 0700);
	outPath.Append("keep_awake_flags");
	return true;
}

static bool
screensaver_settings_path(BPath& outPath)
{
	if (find_directory(B_USER_SETTINGS_DIRECTORY, &outPath) != B_OK)
		return false;
	outPath.Append("ScreenSaver_settings");
	return true;
}

int32_t
renku_shell_set_keep_awake(uint8_t enabled)
{
	BPath ssPath;
	BPath sidecar;
	if (!screensaver_settings_path(ssPath) || !keep_awake_sidecar_path(sidecar))
		return -1;

	BMessage ssMsg;
	bool ssMissing = false;
	if (!read_bmessage_nofollow(ssPath.Path(), ssMsg, &ssMissing))
		return -2;

	int32 curFlags = 0x0f;
	ssMsg.FindInt32("timeflags", &curFlags);

	bool writeSidecarAfter = false;
	bool removeSidecarAfter = false;
	int32 sidecarFlagsToWrite = curFlags;

	if (enabled != 0) {
		struct stat scSt = {};
		if (lstat(sidecar.Path(), &scSt) != 0)
			writeSidecarAfter = true;
		if (ssMsg.ReplaceInt32("timeflags", 0) != B_OK)
			ssMsg.AddInt32("timeflags", 0);
	} else {
		int32 savedFlags = 0x0f;
		int sfd = open(sidecar.Path(), O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
		if (sfd >= 0) {
			struct stat sSt = {};
			if (fstat(sfd, &sSt) == 0 && S_ISREG(sSt.st_mode)) {
				char buf[32] = {};
				ssize_t n = read(sfd, buf, sizeof(buf) - 1);
				if (n > 0) {
					char* endp = nullptr;
					long v = std::strtol(buf, &endp, 10);
					if (endp != buf && v >= 0 && v <= 0xffff)
						savedFlags = static_cast<int32>(v);
				}
			}
			close(sfd);
		}
		removeSidecarAfter = true;
		if (ssMsg.ReplaceInt32("timeflags", savedFlags) != B_OK)
			ssMsg.AddInt32("timeflags", savedFlags);
	}

	if (!atomic_write_bmessage_private(ssPath.Path(), ssMsg))
		return -3;

	if (writeSidecarAfter) {
		char buf[32];
		int n = snprintf(buf, sizeof(buf), "%d\n", static_cast<int>(sidecarFlagsToWrite));
		if (n > 0)
			(void)atomic_write_bytes_private(sidecar.Path(), buf, static_cast<size_t>(n));
	} else if (removeSidecarAfter) {
		unlink(sidecar.Path());
	}
	return 0;
}

int32_t
renku_shell_set_volume(float normalized, uint8_t muted)
{
	if (!std::isfinite(normalized) || normalized < 0.0f)
		normalized = 0.0f;
	if (normalized > 1.0f)
		normalized = 1.0f;

	MixerControls mixer;
	if (!mixer.Open())
		return -1;

	if (mixer.mute != nullptr) {
		int32 m = muted != 0 ? 1 : 0;
		mixer.mute->SetValue(&m, sizeof(m), system_time());
	}
	if (mixer.gain != nullptr) {
		float minV = mixer.gain->MinValue();
		float maxV = mixer.gain->MaxValue();
		float db = minV + (maxV - minV) * normalized;
		float values[8];
		int32 channels = mixer.gain->CountChannels();
		if (channels < 1)
			channels = 1;
		if (channels > 8)
			channels = 8;
		for (int32 i = 0; i < channels; ++i)
			values[i] = db;
		mixer.gain->SetValue(values, sizeof(float) * channels, system_time());
	}
	return 0;
}

int32_t
renku_shell_query_status(RenkuShellStatusRaw* out)
{
	if (out == nullptr)
		return -1;
	std::memset(out, 0, sizeof(*out));
	out->brightness = 0.75f;
	out->night_shift_kelvin = 3800;
	out->volume = 0.65f;

	// 1. Dark Mode
	if (be_app != nullptr) {
		rgb_color fg = ui_color(B_PANEL_TEXT_COLOR);
		rgb_color bg = ui_color(B_PANEL_BACKGROUND_COLOR);
		out->dark_mode = (fg.Brightness() > bg.Brightness()) ? 1 : 0;
	}

	// 2. Display brightness & active display mode
	{
		BScreen screen(B_MAIN_SCREEN_ID);
		if (screen.IsValid()) {
			float b = 0.75f;
			if (screen.GetBrightness(&b) == B_OK) {
				out->brightness = b;
				out->brightness_supported = 1;
			}
			display_mode mode;
			if (screen.GetMode(&mode) == B_OK) {
				out->display_width = mode.timing.h_display;
				out->display_height = mode.timing.v_display;
				uint64_t denom = static_cast<uint64_t>(mode.timing.h_total)
					* static_cast<uint64_t>(mode.timing.v_total);
				if (denom > 0) {
					out->display_refresh_hz = static_cast<uint32_t>(
						(static_cast<uint64_t>(mode.timing.pixel_clock) * 1000ULL + denom / 2)
						/ denom);
				}
			}
		}
	}

	// 3. Night Shift & Appearance mode (dlsym for forward/backward compatibility)
	{
		typedef bool (*GetNsEnabledFn)(void);
		typedef uint32 (*GetNsKelvinFn)(void);
		typedef int32 (*GetAppModeFn)(void);
		static const GetNsEnabledFn getEn = reinterpret_cast<GetNsEnabledFn>(
			dlsym(RTLD_DEFAULT, "_Z22ui_night_shift_enabledv"));
		static const GetNsKelvinFn getK = reinterpret_cast<GetNsKelvinFn>(
			dlsym(RTLD_DEFAULT, "_Z21ui_night_shift_kelvinv"));
		static const GetAppModeFn getMode = reinterpret_cast<GetAppModeFn>(
			dlsym(RTLD_DEFAULT, "_Z18ui_appearance_modev"));
		if (getEn != nullptr)
			out->night_shift_enabled = getEn() ? 1 : 0;
		if (getK != nullptr)
			out->night_shift_kelvin = getK();
		if (getMode != nullptr) {
			int32 m = getMode();
			out->appearance_mode = (m >= 0 && m <= 2) ? static_cast<uint8_t>(m) : 0;
		}
	}

	// Keep Awake state
	{
		BPath sidecar;
		struct stat scSt = {};
		if (keep_awake_sidecar_path(sidecar)
			&& lstat(sidecar.Path(), &scSt) == 0 && S_ISREG(scSt.st_mode)) {
			out->keep_awake = 1;
		}
	}

	// 4. DND state from notification_server
	{
		BMessenger server(kNotificationServerSig);
		if (server.IsValid()) {
			BMessage req(kNotifGetDnd);
			BMessage reply;
			if (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK) {
				bool dnd = false;
				if (reply.FindBool("dnd", &dnd) == B_OK)
					out->dnd_enabled = dnd ? 1 : 0;
				int64 dndUntil = 0;
				if (reply.FindInt64("dnd_until", &dndUntil) == B_OK)
					out->dnd_until = dndUntil;
			}
		}
	}

	// 5. Audio mixer master volume & mute
	{
		MixerControls mixer;
		if (mixer.Open()) {
			out->audio_available = 1;
			copy_str(out->audio_device, sizeof(out->audio_device), mixer.nodeName);
			if (mixer.mute != nullptr) {
				int32 m = 0;
				size_t sz = sizeof(m);
				bigtime_t when = 0;
				if (mixer.mute->GetValue(&m, &sz, &when) == B_OK)
					out->muted = (m != 0) ? 1 : 0;
			}
			if (mixer.gain != nullptr) {
				float values[8] = {};
				size_t sz = sizeof(values);
				bigtime_t when = 0;
				if (mixer.gain->GetValue(values, &sz, &when) == B_OK) {
					float minV = mixer.gain->MinValue();
					float maxV = mixer.gain->MaxValue();
					if (maxV > minV) {
						float norm = (values[0] - minV) / (maxV - minV);
						if (norm < 0.0f) norm = 0.0f;
						if (norm > 1.0f) norm = 1.0f;
						out->volume = norm;
					}
				}
			}
		}
	}

	// 6. Real network interface type (Wi-Fi vs Ethernet), SSID & signal strength
	// via Haiku's official BNetworkRoster / BNetworkInterface / BNetworkDevice.
	{
		BNetworkRoster& roster = BNetworkRoster::Default();
		BNetworkInterface iface;
		uint32 cookie = 0;

		int32 bestScore = -1;
		char bestName[IF_NAMESIZE] = {};
		char bestIpv4[INET_ADDRSTRLEN] = {};
		uint8_t bestKind = 0;
		bool bestConnected = false;

		while (roster.GetNextInterface(&cookie, iface) == B_OK) {
			uint32 flags = iface.Flags();
			if ((flags & IFF_LOOPBACK) != 0)
				continue;

			const char* ifName = iface.Name();
			if (ifName == nullptr || ifName[0] == '\0')
				continue;

			BNetworkDevice device(ifName);
			bool isWireless = device.IsWireless();
			bool isEthernet = !isWireless && device.IsEthernet();
			bool isUp = (flags & IFF_UP) != 0;
			bool hasLink = (flags & IFF_LINK) != 0;

			char ipv4Buf[INET_ADDRSTRLEN] = {};
			bool hasIpv4 = false;
			int32 addrIdx = iface.FindFirstAddress(AF_INET);
			if (addrIdx >= 0) {
				BNetworkInterfaceAddress ifAddr;
				if (iface.GetAddressAt(addrIdx, ifAddr) == B_OK
					&& !ifAddr.Address().IsEmpty()) {
					BString s = ifAddr.Address().ToString(false);
					if (s.Length() > 0 && s != "0.0.0.0") {
						copy_str(ipv4Buf, sizeof(ipv4Buf), s.String());
						hasIpv4 = true;
					}
				}
			}

			int32 score = 0;
			if (isUp && hasLink && hasIpv4)
				score = 100;
			else if (isUp && hasIpv4)
				score = 80;
			else if (isUp && hasLink)
				score = 40;
			else if (isUp)
				score = 10;

			if (isWireless)
				score += 2;
			else if (isEthernet)
				score += 1;

			if (score > bestScore) {
				bestScore = score;
				copy_str(bestName, sizeof(bestName), ifName);
				copy_str(bestIpv4, sizeof(bestIpv4), ipv4Buf);
				bestKind = isWireless ? 2 : (isEthernet ? 1 : 0);
				bestConnected = isUp && (hasIpv4 || hasLink);
			}
		}

		if (bestScore >= 0) {
			out->network_kind = bestKind;
			out->wifi_connected = bestConnected ? 1 : 0;
			copy_str(out->ipv4, sizeof(out->ipv4), bestIpv4);
			const char* nm = bestName;
			if (std::strncmp(nm, "/dev/net/", 9) == 0)
				nm += 9;
			copy_str(out->wifi_label, sizeof(out->wifi_label), nm);

			if (bestKind == 2) {
				BNetworkDevice device(bestName);
				BNetworkAddress hwAddr;
				if (device.GetHardwareAddress(hwAddr) == B_OK && !hwAddr.IsEmpty())
					copy_str(out->wifi_mac, sizeof(out->wifi_mac), hwAddr.ToString(false).String());
				uint32 assocCookie = 0;
				wireless_network assocNet = {};
				if (device.GetNextAssociatedNetwork(assocCookie, assocNet) == B_OK) {
					if (assocNet.name[0] != '\0') {
						char ssidBuf[33] = {};
						std::memcpy(ssidBuf, assocNet.name, 32);
						copy_str(out->wifi_ssid, sizeof(out->wifi_ssid), ssidBuf);
					}
					if (assocNet.signal_strength > 0) {
						out->wifi_signal = std::min<uint8_t>(assocNet.signal_strength, 100);
						out->wifi_signal_valid = 1;
					}

					// Some drivers return empty name or zero RSSI from station info;
					// consult the cached scan table (non-blocking) by BSSID to fill.
					if (out->wifi_ssid[0] == '\0' || out->wifi_signal_valid == 0) {
						wireless_network* nets = nullptr;
						uint32 netCount = 0;
						if (device.GetNetworks(nets, netCount) == B_OK && nets != nullptr) {
							for (uint32 j = 0; j < netCount; ++j) {
								bool sameBssid = !assocNet.address.IsEmpty()
									&& nets[j].address == assocNet.address;
								bool sameSsid = out->wifi_ssid[0] != '\0'
									&& std::strncmp(nets[j].name, out->wifi_ssid, 32) == 0;
								if (sameBssid || sameSsid) {
									if (out->wifi_ssid[0] == '\0' && nets[j].name[0] != '\0') {
										char ssidBuf[33] = {};
										std::memcpy(ssidBuf, nets[j].name, 32);
										copy_str(out->wifi_ssid, sizeof(out->wifi_ssid), ssidBuf);
									}
									if (nets[j].signal_strength > 0) {
										uint8_t sig = std::min<uint8_t>(nets[j].signal_strength, 100);
										if (sameBssid || sig > out->wifi_signal) {
											out->wifi_signal = sig;
											out->wifi_signal_valid = 1;
										}
									}
									if (sameBssid)
										break;
								}
							}
							delete[] nets;
						}
					}
				}
			}
		}
	}

	// 7. ACPI Battery (/dev/power/acpi_battery/*)
	{
		BDirectory dir("/dev/power/acpi_battery");
		BEntry entry;
		if (dir.InitCheck() == B_OK && dir.GetNextEntry(&entry) == B_OK) {
			BPath path;
			if (entry.GetPath(&path) == B_OK) {
				int fd = open(path.Path(), O_RDONLY);
				if (fd >= 0) {
					AcpiBatteryInfo info = {};
					AcpiExtendedBatteryInfo ext = {};
					if (ioctl(fd, kIoctlGetBatteryInfo, &info, sizeof(info)) == 0
						&& ioctl(fd, kIoctlGetExtendedBatteryInfo, &ext, sizeof(ext)) == 0
						&& ext.last_full_charge > 0
						&& ext.last_full_charge != 0xffffffffU
						&& info.capacity != 0xffffffffU) {
						uint64_t pct = (static_cast<uint64_t>(info.capacity) * 100ULL)
							/ static_cast<uint64_t>(ext.last_full_charge);
						if (pct > 100ULL)
							pct = 100ULL;
						out->battery_present = 1;
						out->battery_percent = static_cast<uint8_t>(pct);
						bool acOnline = false;
						if (read_acpi_ac_online(&acOnline)) {
							out->battery_charging = (acOnline
								&& (info.state & kBatteryDischarging) == 0) ? 1 : 0;
						} else {
							out->battery_charging = (info.state & kBatteryCharging) != 0 ? 1 : 0;
						}
						out->battery_capacity = info.capacity;
						out->battery_full_charge = ext.last_full_charge;
						out->battery_design_capacity = ext.design_capacity;
						out->battery_rate = info.current_rate;
						out->battery_voltage_mv = info.voltage;
						out->battery_power_unit = ext.power_unit;
					}
					close(fd);
				}
			}
		}
	}

	// 8. Bluetooth & MediaPlayer running status + live playback/title/URI state
	if (be_roster != nullptr) {
		out->bluetooth_running = be_roster->IsRunning(kBluetoothServerSig) ? 1 : 0;
		out->media_player_running = be_roster->IsRunning(kMediaPlayerSig) ? 1 : 0;
		if (out->media_player_running != 0) {
			BMessenger player(kMediaPlayerSig);
			MediaTrackInfo info;
			if (find_media_player_window(player, nullptr, &info)) {
				out->media_playing = info.playing ? 1 : 0;
				copy_str(out->media_title, sizeof(out->media_title), info.title);
				copy_str(out->media_author, sizeof(out->media_author), info.author);
				copy_str(out->media_album, sizeof(out->media_album), info.album);
				copy_str(out->media_uri, sizeof(out->media_uri), info.uri);
				out->media_position_us = info.position_us;
				out->media_duration_us = info.duration_us;
			}
		}
	}

	return 0;
}

int32_t
renku_shell_media_control(int32_t action)
{
	// action: 0 = TogglePlaying, 1 = Next, 2 = Prev
	BMessenger player(kMediaPlayerSig);
	int32 windowIdx = 0;
	if (!find_media_player_window(player, &windowIdx, nullptr))
		return -1;

	const char* prop = (action == 1) ? "Next"
		: (action == 2) ? "Prev"
		: "TogglePlaying";
	BMessage msg(B_EXECUTE_PROPERTY);
	msg.AddSpecifier(prop);
	msg.AddSpecifier("Window", windowIdx);
	BMessage reply;
	if (player.SendMessage(&msg, &reply, kIpcTimeout, kIpcTimeout) != B_OK)
		return -2;
	int32 err = B_OK;
	if (reply.FindInt32("error", &err) == B_OK && err != B_OK)
		return -3;
	return 0;
}

int32_t
renku_shell_media_seek(int64_t position_us)
{
	if (position_us < 0)
		position_us = 0;
	BMessenger player(kMediaPlayerSig);
	int32 windowIdx = 0;
	if (!find_media_player_window(player, &windowIdx, nullptr))
		return -1;

	BMessage msg(B_SET_PROPERTY);
	msg.AddSpecifier("Position");
	msg.AddSpecifier("Window", windowIdx);
	msg.AddInt64("data", position_us);
	BMessage reply;
	if (player.SendMessage(&msg, &reply, kIpcTimeout, kIpcTimeout) != B_OK)
		return -2;
	int32 err = B_OK;
	if (reply.FindInt32("error", &err) == B_OK && err != B_OK)
		return -3;
	return 0;
}

int32_t
renku_shell_activate_media_player(void)
{
	if (be_roster == nullptr)
		return -1;
	team_id team = be_roster->TeamFor(kMediaPlayerSig);
	if (team < 0)
		return -2;
	return (be_roster->ActivateApp(team) == B_OK) ? 0 : -3;
}

typedef void (*RenkuAudioOutputCallback)(
	int32_t addon,
	int32_t flavor_id,
	const char* name,
	uint8_t active,
	void* user_data);

int32_t
renku_shell_list_audio_outputs(RenkuAudioOutputCallback cb, void* user_data)
{
	status_t err = B_OK;
	BMediaRoster* roster = BMediaRoster::Roster(&err);
	if (roster == nullptr || err != B_OK)
		return -1;

	dormant_node_info activeDormant = {};
	bool hasActiveDormant = false;
	char activeName[B_MEDIA_NAME_LENGTH] = {};
	media_node outNode;
	if (roster->GetAudioOutput(&outNode) == B_OK) {
		if (roster->GetDormantNodeFor(outNode, &activeDormant) == B_OK)
			hasActiveDormant = true;
		live_node_info liveInfo;
		if (roster->GetLiveNodeInfo(outNode, &liveInfo) == B_OK)
			copy_str(activeName, sizeof(activeName), liveInfo.name);
		roster->ReleaseNode(outNode);
	}

	media_format fmt;
	fmt.Clear();
	fmt.type = B_MEDIA_RAW_AUDIO;
	dormant_node_info nodes[32];
	int32 count = 32;
	if (roster->GetDormantNodes(nodes, &count, &fmt, nullptr, nullptr,
			B_BUFFER_CONSUMER | B_PHYSICAL_OUTPUT) != B_OK) {
		return -2;
	}

	if (cb != nullptr) {
		for (int32 i = 0; i < count; ++i) {
			bool isActive = false;
			if (hasActiveDormant) {
				isActive = (nodes[i].addon == activeDormant.addon
					&& nodes[i].flavor_id == activeDormant.flavor_id);
			}
			if (!isActive && activeName[0] != '\0'
				&& std::strcmp(nodes[i].name, activeName) == 0) {
				isActive = true;
			}
			cb(nodes[i].addon, nodes[i].flavor_id, nodes[i].name,
				isActive ? 1 : 0, user_data);
		}
	}
	return 0;
}

int32_t
renku_shell_set_audio_output(int32_t addon, int32_t flavor_id)
{
	status_t err = B_OK;
	BMediaRoster* roster = BMediaRoster::Roster(&err);
	if (roster == nullptr || err != B_OK)
		return -1;

	media_format fmt;
	fmt.Clear();
	fmt.type = B_MEDIA_RAW_AUDIO;
	dormant_node_info nodes[32];
	int32 count = 32;
	if (roster->GetDormantNodes(nodes, &count, &fmt, nullptr, nullptr,
			B_BUFFER_CONSUMER | B_PHYSICAL_OUTPUT) != B_OK) {
		return -2;
	}

	for (int32 i = 0; i < count; ++i) {
		if (nodes[i].addon == addon && nodes[i].flavor_id == flavor_id)
			return (roster->SetAudioOutput(nodes[i]) == B_OK) ? 0 : -3;
	}
	return -4;
}

int32_t
renku_shell_decode_media_thumbnail(const char* path, int64_t position_us,
	uint8_t* out_bgra, uint32_t target_dim)
{
	if (path == nullptr || path[0] == '\0' || out_bgra == nullptr
		|| target_dim < 16 || target_dim > 256) {
		return -1;
	}

	struct stat pathSt = {};
	if (lstat(path, &pathSt) != 0 || !S_ISREG(pathSt.st_mode))
		return -2;

	entry_ref ref;
	if (get_ref_for_path(path, &ref) != B_OK)
		return -2;

	BMediaFile* file = new (std::nothrow) BMediaFile(&ref);
	if (file == nullptr || file->InitCheck() != B_OK) {
		delete file;
		return -3;
	}

	BMediaTrack* videoTrack = nullptr;
	media_format encFmt;
	int32 trackCount = std::min<int32>(file->CountTracks(), 32);
	for (int32 i = 0; i < trackCount; ++i) {
		BMediaTrack* track = file->TrackAt(i);
		if (track == nullptr)
			continue;
		encFmt.Clear();
		if (track->EncodedFormat(&encFmt) == B_OK
			&& (encFmt.type == B_MEDIA_ENCODED_VIDEO
				|| encFmt.type == B_MEDIA_RAW_VIDEO)) {
			videoTrack = track;
			break;
		}
		file->ReleaseTrack(track);
	}

	if (videoTrack == nullptr) {
		delete file;
		return -4;
	}

	uint32_t w = (encFmt.type == B_MEDIA_RAW_VIDEO)
		? encFmt.u.raw_video.display.line_width
		: encFmt.u.encoded_video.output.display.line_width;
	uint32_t h = (encFmt.type == B_MEDIA_RAW_VIDEO)
		? encFmt.u.raw_video.display.line_count
		: encFmt.u.encoded_video.output.display.line_count;
	if (w == 0 || h == 0 || w > 8192 || h > 8192) {
		file->ReleaseTrack(videoTrack);
		delete file;
		return -5;
	}

	media_format decFmt;
	decFmt.Clear();
	decFmt.type = B_MEDIA_RAW_VIDEO;
	decFmt.u.raw_video.display.format = B_RGB32;
	decFmt.u.raw_video.display.line_width = w;
	decFmt.u.raw_video.display.line_count = h;
	decFmt.u.raw_video.display.bytes_per_row = w * 4;
	if (videoTrack->DecodedFormat(&decFmt) != B_OK
		|| decFmt.type != B_MEDIA_RAW_VIDEO
		|| (decFmt.u.raw_video.display.format != B_RGB32
			&& decFmt.u.raw_video.display.format != B_RGBA32)) {
		file->ReleaseTrack(videoTrack);
		delete file;
		return -6;
	}

	uint32_t dw = decFmt.u.raw_video.display.line_width;
	uint32_t dh = decFmt.u.raw_video.display.line_count;
	uint32_t stride = std::max<uint32_t>(decFmt.u.raw_video.display.bytes_per_row, dw * 4U);
	if (dw == 0 || dh == 0 || dw > 8192 || dh > 8192
		|| stride > 65536 || static_cast<uint64_t>(stride) * dh > 64ULL * 1024ULL * 1024ULL) {
		file->ReleaseTrack(videoTrack);
		delete file;
		return -7;
	}

	int64 totalFrames = videoTrack->CountFrames();
	bigtime_t dur = videoTrack->Duration();
	bool didSeek = false;
	if (totalFrames > 1) {
		bigtime_t seekTarget = position_us > 0
			? static_cast<bigtime_t>(position_us)
			: (dur > 5000000LL ? 1000000LL : (dur / 4));
		if (seekTarget > 0 && (dur <= 0 || seekTarget < dur)) {
			didSeek = (videoTrack->SeekToTime(&seekTarget, B_MEDIA_SEEK_CLOSEST_BACKWARD) == B_OK);
		}
	}

	const size_t bufBytes = static_cast<size_t>(stride) * static_cast<size_t>(dh);
	std::unique_ptr<uint8_t[]> raw(new (std::nothrow) uint8_t[bufBytes]);
	if (!raw) {
		file->ReleaseTrack(videoTrack);
		delete file;
		return -7;
	}
	std::memset(raw.get(), 0, bufBytes);
	int64 framesRead = 1;
	media_header mh = {};
	status_t readSt = videoTrack->ReadFrames(raw.get(), &framesRead, &mh);
	if ((readSt != B_OK || framesRead <= 0) && didSeek) {
		int64 zero = 0;
		if (videoTrack->SeekToFrame(&zero) == B_OK) {
			framesRead = 1;
			readSt = videoTrack->ReadFrames(raw.get(), &framesRead, &mh);
		}
	}
	file->ReleaseTrack(videoTrack);
	delete file;

	if (readSt != B_OK || framesRead <= 0)
		return -8;

	// Center-crop to square and box-average into target_dim x target_dim BGRA
	uint32_t side = std::min(dw, dh);
	uint32_t cropX = (dw - side) / 2;
	uint32_t cropY = (dh - side) / 2;
	for (uint32_t dy = 0; dy < target_dim; ++dy) {
		uint32_t sy0 = cropY + static_cast<uint32_t>((static_cast<uint64_t>(dy) * side) / target_dim);
		uint32_t sy1 = cropY + static_cast<uint32_t>((static_cast<uint64_t>(dy + 1) * side) / target_dim);
		if (sy1 <= sy0) sy1 = std::min(cropY + side, sy0 + 1);
		for (uint32_t dx = 0; dx < target_dim; ++dx) {
			uint32_t sx0 = cropX + static_cast<uint32_t>((static_cast<uint64_t>(dx) * side) / target_dim);
			uint32_t sx1 = cropX + static_cast<uint32_t>((static_cast<uint64_t>(dx + 1) * side) / target_dim);
			if (sx1 <= sx0) sx1 = std::min(cropX + side, sx0 + 1);

			uint64_t sb = 0, sg = 0, sr = 0, cnt = 0;
			for (uint32_t sy = sy0; sy < sy1; ++sy) {
				const uint8_t* row = raw.get() + static_cast<size_t>(sy) * stride;
				for (uint32_t sx = sx0; sx < sx1; ++sx) {
					const uint8_t* px = row + static_cast<size_t>(sx) * 4;
					sb += px[0];
					sg += px[1];
					sr += px[2];
					++cnt;
				}
			}
			if (cnt == 0) cnt = 1;
			uint8_t* dst = out_bgra + (static_cast<size_t>(dy) * target_dim + dx) * 4;
			dst[0] = static_cast<uint8_t>(sb / cnt);
			dst[1] = static_cast<uint8_t>(sg / cnt);
			dst[2] = static_cast<uint8_t>(sr / cnt);
			dst[3] = 255;
		}
	}
	return 0;
}

int32_t
renku_shell_install_tray(const char* addon_path)
{
	if (addon_path == nullptr || addon_path[0] == '\0')
		return -1;

	BDeskbar deskbar;
	if (!deskbar.IsRunning())
		return -2;
	if (deskbar.HasItem(kTrayItemName))
		deskbar.RemoveItem(kTrayItemName);

	entry_ref ref;
	if (get_ref_for_path(addon_path, &ref) != B_OK)
		return -3;
	return (deskbar.AddItem(&ref) == B_OK) ? 0 : -4;
}

int32_t
renku_shell_remove_tray(void)
{
	BDeskbar deskbar;
	if (!deskbar.IsRunning())
		return -1;
	if (!deskbar.HasItem(kTrayItemName))
		return 0;
	return (deskbar.RemoveItem(kTrayItemName) == B_OK) ? 0 : -2;
}

typedef void (*RenkuWifiCallback)(
	const char* ssid,
	const char* bssid,
	uint8_t signal,
	uint8_t encrypted,
	uint8_t connected,
	uint32_t auth_mode,
	void* user_data);

int32_t
renku_shell_list_wifi_networks(uint8_t do_scan, RenkuWifiCallback cb,
	void* user_data)
{
	char devName[IF_NAMESIZE] = {};
	if (!find_primary_wireless_device(devName, sizeof(devName)))
		return -1;

	BNetworkDevice device(devName);
	if (do_scan != 0)
		device.Scan(true, true);

	std::vector<BNetworkAddress> associated;
	{
		uint32 cookie = 0;
		BNetworkAddress addr;
		while (device.GetNextAssociatedNetwork(cookie, addr) == B_OK)
			associated.push_back(addr);
	}

	wireless_network* nets = nullptr;
	uint32 count = 0;
	status_t st = device.GetNetworks(nets, count);
	if (st != B_OK || nets == nullptr)
		return 0;

	if (cb != nullptr) {
		for (uint32 i = 0; i < count; ++i) {
			char ssidBuf[33] = {};
			std::memcpy(ssidBuf, nets[i].name, 32);
			BString bssid = nets[i].address.ToString(false);
			bool isConn = false;
			for (const BNetworkAddress& a : associated) {
				if (a == nets[i].address) {
					isConn = true;
					break;
				}
			}
			uint8_t sig = std::min<uint8_t>(nets[i].signal_strength, 100);
			uint8_t enc = ((nets[i].flags & B_NETWORK_IS_ENCRYPTED) != 0
				|| nets[i].authentication_mode != B_NETWORK_AUTHENTICATION_NONE)
				? 1 : 0;
			cb(ssidBuf, bssid.String(), sig, enc, isConn ? 1 : 0,
				nets[i].authentication_mode, user_data);
		}
	}

	delete[] nets;
	return 0;
}

int32_t
renku_shell_join_wifi_network(const char* ssid, const char* password)
{
	if (ssid == nullptr || ssid[0] == '\0')
		return -1;
	char devName[IF_NAMESIZE] = {};
	if (!find_primary_wireless_device(devName, sizeof(devName)))
		return -2;
	BNetworkDevice device(devName);
	const char* pw = (password != nullptr && password[0] != '\0') ? password : nullptr;
	return (device.JoinNetwork(ssid, pw) == B_OK) ? 0 : -3;
}

int32_t
renku_shell_leave_wifi_network(const char* ssid)
{
	if (ssid == nullptr || ssid[0] == '\0')
		return -1;
	char devName[IF_NAMESIZE] = {};
	if (!find_primary_wireless_device(devName, sizeof(devName)))
		return -2;
	BNetworkDevice device(devName);
	return (device.LeaveNetwork(ssid) == B_OK) ? 0 : -3;
}

int32_t
renku_shell_set_bluetooth_enabled(uint8_t enabled)
{
	if (be_roster == nullptr)
		return -1;

	if (enabled != 0) {
		if (!be_roster->IsRunning(kBluetoothServerSig)) {
			status_t st = be_roster->Launch(kBluetoothServerSig);
			if (st != B_OK && st != B_ALREADY_RUNNING)
				return -2;
		}
		return 0;
	}

	{
		std::lock_guard<std::mutex> guard(gBtLocalMutex);
		gBtLocalDevice = nullptr;
	}
	if (be_roster->IsRunning(kBluetoothServerSig)) {
		BMessenger bt(kBluetoothServerSig);
		if (send_quit_bounded(bt) != B_OK) {
			return -3;
		}
	}
	return 0;
}

typedef void (*RenkuBtCallback)(
	const char* name,
	const char* address,
	uint8_t major_class,
	uint8_t conn_state,
	void* user_data);

int32_t
renku_shell_list_bluetooth_devices(uint8_t do_scan, RenkuBtCallback cb,
	void* user_data)
{
	std::lock_guard<std::mutex> btGuard(gBtLocalMutex);
	Bluetooth::LocalDevice* local = acquire_bt_local_device_locked();
	if (local == nullptr)
		return -1;

	// 1. Emit known / paired devices immediately.
	BObjectList<Bluetooth::RemoteDevice> known
		= Bluetooth::RemoteDevice::GetRemoteDevices(local);
	for (int32 i = 0; i < known.CountItems(); ++i) {
		Bluetooth::RemoteDevice* rd = known.ItemAt(i);
		if (rd == nullptr)
			continue;
		if (cb != nullptr) {
			BString addr = Bluetooth::bdaddrUtils::ToString(
				rd->GetBluetoothAddress());
			BString name = rd->GetCachedFriendlyName();
			if (name.IsEmpty())
				name = addr;
			uint8_t maj = rd->GetDeviceClass().MajorDeviceClass();
			uint8_t st = 2;
			switch (rd->GetConnectionState()) {
				case Bluetooth::RemoteDevice::CONNECTED:
					st = 0;
					break;
				case Bluetooth::RemoteDevice::CONNECTING:
					st = 1;
					break;
				default:
					st = 2;
					break;
			}
			cb(name.String(), addr.String(), maj, st, user_data);
		}
		delete rd;
	}

	// 2. Optionally run a bounded 5-second Bluetooth HCI discovery scan.
	if (do_scan != 0 && cb != nullptr) {
		Bluetooth::DiscoveryAgent* agent = local->GetDiscoveryAgent();
		if (agent != nullptr) {
			sem_id doneSem = create_sem(0, "renku_bt_scan");
			if (doneSem >= 0) {
				auto* listener = new (std::nothrow) ShellBtDiscoveryListener();
				if (listener != nullptr) {
					listener->SetSem(doneSem);
					thread_id listenerTid = listener->Thread();
					const uint32 kGiacAccessCode = 0x9E8B33U;
					if (agent->StartInquiry(kGiacAccessCode, listener, 5) == B_OK) {
						bigtime_t deadline = system_time() + 6200000LL;
						status_t waitSt = B_INTERRUPTED;
						while (waitSt == B_INTERRUPTED) {
							waitSt = acquire_sem_etc(doneSem, 1,
								B_ABSOLUTE_TIMEOUT, deadline);
						}
						if (waitSt != B_OK)
							agent->CancelInquiry(listener);
					}
					std::vector<BtDiscoveredItem> discovered;
					listener->DetachSem();
					if (listener->Lock()) {
						discovered = listener->TakeItemsAndDetachSem();
						listener->Quit();
					} else {
						send_quit_bounded(BMessenger(nullptr, listener));
					}
					if (listenerTid >= 0 && listenerTid != find_thread(nullptr)) {
						status_t dummy = B_OK;
						while (wait_for_thread(listenerTid, &dummy) == B_INTERRUPTED) {
						}
					}
					for (const BtDiscoveredItem& item : discovered) {
						cb(item.name.c_str(), item.addr.c_str(),
							item.majorClass, 2, user_data);
					}
				}
				delete_sem(doneSem);
			}
		}
	}

	return 0;
}

int32_t
renku_shell_bluetooth_connect(const char* address, uint8_t connect)
{
	if (address == nullptr || address[0] == '\0')
		return -1;
	std::lock_guard<std::mutex> btGuard(gBtLocalMutex);
	Bluetooth::LocalDevice* local = acquire_bt_local_device_locked();
	if (local == nullptr)
		return -2;

	bdaddr_t targetAddr = Bluetooth::bdaddrUtils::FromString(address);
	BObjectList<Bluetooth::RemoteDevice> known
		= Bluetooth::RemoteDevice::GetRemoteDevices(local);

	Bluetooth::RemoteDevice* match = nullptr;
	for (int32 i = 0; i < known.CountItems(); ++i) {
		Bluetooth::RemoteDevice* rd = known.ItemAt(i);
		if (rd == nullptr)
			continue;
		if (match == nullptr
			&& Bluetooth::bdaddrUtils::Compare(rd->GetBluetoothAddress(), targetAddr)) {
			match = rd;
		} else {
			delete rd;
		}
	}

	if (match == nullptr)
		match = new (std::nothrow) Bluetooth::RemoteDevice(BString(address));
	if (match == nullptr)
		return -3;

	status_t st = (connect != 0) ? match->Connect() : match->Disconnect(false);
	delete match;
	return (st == B_OK) ? 0 : -4;
}

int32_t
renku_shell_is_team_shell(int32_t pid)
{
	if (pid <= 10 || pid == static_cast<int32_t>(getpid()))
		return 0;
	team_info ti = {};
	if (get_team_info(static_cast<team_id>(pid), &ti) != B_OK)
		return 0;
	if (ti.uid != geteuid())
		return 0;

	if (be_roster != nullptr) {
		app_info ai;
		if (be_roster->GetRunningAppInfo(static_cast<team_id>(pid), &ai) == B_OK) {
			if (std::strcmp(ai.signature, "application/x-vnd.RenkuOS-ControlCenter") == 0
				|| std::strcmp(ai.signature, "application/x-vnd.RenkuOS-NotificationCenter") == 0) {
				return 1;
			}
		}
	}

	// Match strictly the executable basename of argv[0] (first whitespace token
	// of ti.args) rather than substring-matching arbitrary command arguments.
	char argv0[sizeof(ti.args)] = {};
	size_t i = 0;
	while (i + 1 < sizeof(argv0) && ti.args[i] != '\0'
		&& ti.args[i] != ' ' && ti.args[i] != '\t'
		&& ti.args[i] != '\r' && ti.args[i] != '\n') {
		argv0[i] = ti.args[i];
		++i;
	}
	argv0[i] = '\0';
	const char* slash = std::strrchr(argv0, '/');
	const char* base = (slash != nullptr) ? (slash + 1) : argv0;
	if (std::strcmp(base, "ControlCenter") == 0
		|| std::strcmp(base, "NotificationCenter") == 0
		|| std::strcmp(base, "RenkuControlCenter") == 0
		|| std::strcmp(base, "RenkuNotificationCenter") == 0
		|| std::strcmp(base, "renku-control-center") == 0
		|| std::strcmp(base, "renku-notification-center") == 0) {
		return 1;
	}
	return 0;
}

int32_t
renku_shell_dismiss_team(int32_t pid)
{
	if (renku_shell_is_team_shell(pid) != 1)
		return -1;
	BMessenger target(nullptr, static_cast<team_id>(pid));
	if (target.IsValid() && send_quit_bounded(target) == B_OK)
		return 0;
	return (kill(static_cast<pid_t>(pid), SIGTERM) == 0) ? 0 : -2;
}

int32_t
renku_shell_install_shortcut(const char* settings_path, const char* command,
	const char* match_substr, uint32_t key_code, uint32_t required_mods,
	uint32_t forbidden_mods)
{
	if (settings_path == nullptr || command == nullptr || command[0] == '\0'
		|| match_substr == nullptr || match_substr[0] == '\0') {
		return -1;
	}

	BMessage existing;
	bool existingMissing = false;
	if (!read_bmessage_nofollow(settings_path, existing, &existingMissing))
		return -2;

	BMessage updated;
	int32 idx = 0;
	BMessage spec;
	while (existing.FindMessage("spec", idx++, &spec) == B_OK) {
		const char* cmd = nullptr;
		if (spec.FindString("command", &cmd) == B_OK && cmd != nullptr) {
			const char* slash = std::strrchr(cmd, '/');
			const char* base = (slash != nullptr) ? (slash + 1) : cmd;
			if (std::strcmp(cmd, command) == 0 || std::strcmp(base, match_substr) == 0)
				continue;
		}
		updated.AddMessage("spec", &spec);
	}

	BMessage newSpec;
	newSpec.AddString("class", "ShortcutsSpec");
	newSpec.AddString("command", command);
	newSpec.AddInt32("key", static_cast<int32>(key_code));

	// 4 modifier columns: Shift, Control, Command (Alt/Cmd), Option
	newSpec.AddInt32("mcidx", (required_mods & B_SHIFT_KEY) ? 1 : 0);
	newSpec.AddInt32("mcidx", (required_mods & B_CONTROL_KEY) ? 1 : 0);
	newSpec.AddInt32("mcidx", (required_mods & B_COMMAND_KEY) ? 1 : 0);
	newSpec.AddInt32("mcidx", (required_mods & B_OPTION_KEY) ? 1 : 0);

	BMessage tester;
	tester.AddString("class", "HasBitsFieldTester");
	tester.AddInt32("rqBits", static_cast<int32>(required_mods));
	tester.AddInt32("fbBits", static_cast<int32>(forbidden_mods));
	newSpec.AddMessage("modtester", &tester);

	BMessage actuator;
	actuator.AddString("class", "LaunchCommandActuator");
	actuator.AddString("largv", command);
	newSpec.AddMessage("act", &actuator);

	updated.AddMessage("spec", &newSpec);

	if (!atomic_write_bmessage_private(settings_path, updated))
		return -3;
	return 0;
}

static bool
is_trusted_dir_cpp(const char* dirPath)
{
	if (dirPath == nullptr || dirPath[0] != '/')
		return false;
	uid_t euid = geteuid();
	std::string cur(dirPath);
	bool isLeaf = true;
	for (int depth = 0; depth < 64 && !cur.empty(); ++depth) {
		struct stat st = {};
		if (lstat(cur.c_str(), &st) != 0 || S_ISLNK(st.st_mode) || !S_ISDIR(st.st_mode))
			return false;
		if (st.st_uid != 0 && st.st_uid != euid)
			return false;
		if (isLeaf) {
			if ((st.st_mode & 0022) != 0)
				return false;
		} else if ((st.st_mode & 0022) != 0 && (st.st_mode & 01000) == 0) {
			return false;
		}
		isLeaf = false;
		if (cur == "/")
			break;
		size_t slash = cur.find_last_of('/');
		if (slash == std::string::npos)
			break;
		cur = (slash == 0) ? "/" : cur.substr(0, slash);
	}
	return true;
}

static bool
is_allowed_launch_path_cpp(const char* path)
{
	if (path == nullptr || path[0] != '/')
		return false;
	if (std::strstr(path, "/../") != nullptr)
		return false;
	struct stat st = {};
	if (lstat(path, &st) != 0 || S_ISLNK(st.st_mode) || !S_ISREG(st.st_mode))
		return false;
	uid_t euid = geteuid();
	if (st.st_uid != 0 && st.st_uid != euid)
		return false;
	if ((st.st_mode & 0111) == 0 || (st.st_mode & 0022) != 0 || (st.st_mode & 06000) != 0)
		return false;

	char* resolved = realpath(path, nullptr);
	if (resolved == nullptr)
		return false;

	bool allowed = false;
	const char* lastSlash = std::strrchr(resolved, '/');
	if (lastSlash != nullptr) {
		std::string parentDir = (lastSlash == resolved)
			? std::string("/")
			: std::string(resolved, static_cast<size_t>(lastSlash - resolved));
		if (is_trusted_dir_cpp(parentDir.c_str())) {
			allowed = (std::strcmp(resolved, "/boot/system/Tracker") == 0)
				|| (std::strncmp(resolved, "/boot/system/apps/", 18) == 0 && resolved[18] != '\0')
				|| (std::strncmp(resolved, "/boot/system/preferences/", 25) == 0 && resolved[25] != '\0')
				|| (std::strncmp(resolved, "/boot/home/config/apps/", 23) == 0 && resolved[23] != '\0');
			if (!allowed) {
				BPath userApps;
				if (find_directory(B_USER_APPS_DIRECTORY, &userApps) == B_OK
					&& userApps.Path() != nullptr) {
					std::string prefix(userApps.Path());
					if (!prefix.empty() && prefix.back() != '/')
						prefix.push_back('/');
					if (std::strncmp(resolved, prefix.c_str(), prefix.size()) == 0
						&& resolved[prefix.size()] != '\0') {
						allowed = true;
					}
				}
			}
		}
	}
	free(resolved);
	return allowed;
}

int32_t
renku_shell_launch_path(const char* path)
{
	if (path == nullptr || path[0] == '\0' || be_roster == nullptr)
		return -1;
	if (!is_allowed_launch_path_cpp(path))
		return -4;
	entry_ref ref;
	if (get_ref_for_path(path, &ref) != B_OK)
		return -2;
	status_t st = be_roster->Launch(&ref);
	return (st == B_OK || st == B_ALREADY_RUNNING) ? 0 : -3;
}

int32_t
renku_shell_copy_text(const char* text)
{
	if (text == nullptr || be_clipboard == nullptr)
		return -1;
	if (!be_clipboard->Lock())
		return -2;
	be_clipboard->Clear();
	BMessage* clip = be_clipboard->Data();
	status_t st = B_ERROR;
	if (clip != nullptr) {
		st = clip->AddData("text/plain", B_MIME_TYPE, text, std::strlen(text));
		if (st == B_OK)
			st = be_clipboard->Commit();
	}
	be_clipboard->Unlock();
	return (st == B_OK) ? 0 : -3;
}

} // extern "C"

namespace {

static std::mutex gLoadImageMutex;

struct StdinFeederArg {
	int fd = -1;
	bigtime_t deadline = 0;
	std::vector<uint8_t> data;
};

static int32
stdin_feeder_thread_fn(void* raw)
{
	auto* arg = static_cast<StdinFeederArg*>(raw);
	if (arg != nullptr) {
		int fl = fcntl(arg->fd, F_GETFL, 0);
		if (fl >= 0)
			fcntl(arg->fd, F_SETFL, fl | O_NONBLOCK);
		const uint8_t* ptr = arg->data.data();
		size_t left = arg->data.size();
		while (left > 0) {
			bigtime_t now = system_time();
			if (now >= arg->deadline)
				break;
			int waitMs = static_cast<int>((arg->deadline - now + 999LL) / 1000LL);
			if (waitMs > 50)
				waitMs = 50;
			struct pollfd pfd;
			pfd.fd = arg->fd;
			pfd.events = POLLOUT;
			pfd.revents = 0;
			int prc = poll(&pfd, 1, waitMs);
			if (prc < 0) {
				if (errno == EINTR)
					continue;
				break;
			}
			if (prc == 0)
				continue;
			if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0)
				break;
			ssize_t n = write(arg->fd, ptr, left);
			if (n > 0) {
				ptr += static_cast<size_t>(n);
				left -= static_cast<size_t>(n);
			} else if (n < 0 && (errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) {
				continue;
			} else {
				break;
			}
		}
		close(arg->fd);
		delete arg;
	}
	return 0;
}

static void
set_cloexec(int fd)
{
	if (fd >= 0) {
		int flags = fcntl(fd, F_GETFD, 0);
		if (flags >= 0)
			fcntl(fd, F_SETFD, flags | FD_CLOEXEC);
	}
}

} // namespace

extern "C" {

// Fork-free bounded subprocess runner using Haiku's native load_image().
// Never calls fork(), so active Reverse Venus Vulkan shared ringbuffers in the
// parent GPUI process are never marked copy-on-write.
int32_t
renku_shell_run_plugin_nofork(const char* const* argv, int32_t argc,
	const uint8_t* stdin_data, uint32_t stdin_len, uint32_t timeout_ms,
	uint8_t* out_buf, uint32_t out_cap, uint32_t* out_len)
{
	static const uint32_t kMaxPluginOutCap = 256U * 1024U;
	if (argv == nullptr || argc < 1 || argv[0] == nullptr
		|| out_buf == nullptr || out_cap == 0 || out_cap > kMaxPluginOutCap
		|| out_len == nullptr
		|| stdin_len > kMaxPluginOutCap
		|| (stdin_len > 0 && stdin_data == nullptr)) {
		return -1;
	}
	*out_len = 0;
	if (timeout_ms < 50U)
		timeout_ms = 50U;
	if (timeout_ms > 30000U)
		timeout_ms = 30000U;

	// Build an allowlisted environment matching the non-Haiku plugin host so
	// parent secrets or loader variables are never leaked into plugins.
	static const char* const kAllowedEnvVars[] = {
		"PATH", "HOME", "USER", "LANG", "LC_ALL", "LC_MESSAGES", "TERM", "TZ"
	};
	std::vector<std::string> envStrings;
	envStrings.reserve(sizeof(kAllowedEnvVars) / sizeof(kAllowedEnvVars[0]));
	for (const char* name : kAllowedEnvVars) {
		const char* val = std::getenv(name);
		if (val != nullptr) {
			std::string entry(name);
			entry.push_back('=');
			entry.append(val);
			envStrings.push_back(std::move(entry));
		}
	}
	std::vector<const char*> envPtrs;
	envPtrs.reserve(envStrings.size() + 1);
	for (const std::string& entry : envStrings)
		envPtrs.push_back(entry.c_str());
	envPtrs.push_back(nullptr);

	int outPipe[2] = { -1, -1 };
	if (pipe(outPipe) != 0)
		return -2;
	set_cloexec(outPipe[0]);
	set_cloexec(outPipe[1]);

	int inPipe[2] = { -1, -1 };
	bool hasStdin = (stdin_data != nullptr && stdin_len > 0);
	if (hasStdin) {
		if (pipe(inPipe) != 0) {
			close(outPipe[0]);
			close(outPipe[1]);
			return -3;
		}
		set_cloexec(inPipe[0]);
		set_cloexec(inPipe[1]);
	}

	int devNull = open("/dev/null", O_RDWR);
	set_cloexec(devNull);

	thread_id childTid = -1;
	{
		std::lock_guard<std::mutex> guard(gLoadImageMutex);
		int savedIn = dup(STDIN_FILENO);
		int savedOut = dup(STDOUT_FILENO);
		int savedErr = dup(STDERR_FILENO);
		set_cloexec(savedIn);
		set_cloexec(savedOut);
		set_cloexec(savedErr);

		if (hasStdin)
			dup2(inPipe[0], STDIN_FILENO);
		else if (devNull >= 0)
			dup2(devNull, STDIN_FILENO);

		dup2(outPipe[1], STDOUT_FILENO);
		if (devNull >= 0)
			dup2(devNull, STDERR_FILENO);

		// load_image() parses both ELF binaries and #! scripts without fork().
		childTid = load_image(argc, const_cast<const char**>(argv),
			envPtrs.data());

		if (savedIn >= 0) {
			dup2(savedIn, STDIN_FILENO);
			close(savedIn);
		}
		if (savedOut >= 0) {
			dup2(savedOut, STDOUT_FILENO);
			close(savedOut);
		}
		if (savedErr >= 0) {
			dup2(savedErr, STDERR_FILENO);
			close(savedErr);
		}
	}

	if (devNull >= 0)
		close(devNull);
	close(outPipe[1]);
	if (inPipe[0] >= 0)
		close(inPipe[0]);

	if (childTid < 0) {
		close(outPipe[0]);
		if (inPipe[1] >= 0)
			close(inPipe[1]);
		return -4;
	}

	// Start child thread
	if (resume_thread(childTid) != B_OK) {
		kill_team(childTid);
		close(outPipe[0]);
		if (inPipe[1] >= 0)
			close(inPipe[1]);
		return -5;
	}

	const bigtime_t deadline = system_time()
		+ static_cast<bigtime_t>(timeout_ms) * 1000LL;

	// Stream stdin asynchronously with hard deadline so large payloads or hung
	// grandchildren never deadlock teardown.
	thread_id feederTid = -1;
	if (hasStdin && inPipe[1] >= 0) {
		auto* arg = new (std::nothrow) StdinFeederArg();
		if (arg != nullptr) {
			arg->fd = inPipe[1];
			arg->deadline = deadline;
			arg->data.assign(stdin_data, stdin_data + stdin_len);
			feederTid = spawn_thread(stdin_feeder_thread_fn, "renku_plugin_in",
				B_LOW_PRIORITY, arg);
			if (feederTid >= 0) {
				if (resume_thread(feederTid) == B_OK) {
					inPipe[1] = -1; // owned by feeder
				} else {
					kill_thread(feederTid);
					feederTid = -1;
					delete arg;
				}
			} else {
				delete arg;
			}
		}
		if (inPipe[1] >= 0) {
			close(inPipe[1]);
			inPipe[1] = -1;
		}
	}

	// Non-blocking bounded stdout read with hard deadline & strict cap check
	int flags = fcntl(outPipe[0], F_GETFL, 0);
	if (flags >= 0)
		fcntl(outPipe[0], F_SETFL, flags | O_NONBLOCK);

	uint32_t totalRead = 0;
	bool eof = false;
	bool timedOut = false;
	bool exceededCap = false;

	while (!eof && !timedOut && !exceededCap) {
		bigtime_t now = system_time();
		if (now >= deadline) {
			timedOut = true;
			break;
		}
		int waitMs = static_cast<int>((deadline - now + 999LL) / 1000LL);
		if (waitMs > 50)
			waitMs = 50;

		struct pollfd pfd;
		pfd.fd = outPipe[0];
		pfd.events = POLLIN;
		pfd.revents = 0;
		int prc = poll(&pfd, 1, waitMs);
		if (prc < 0) {
			if (errno == EINTR)
				continue;
			eof = true;
			break;
		}
		if (prc > 0 && (pfd.revents & (POLLIN | POLLHUP)) != 0) {
			for (;;) {
				if (system_time() >= deadline) {
					timedOut = true;
					break;
				}
				uint8_t extraByte = 0;
				uint8_t* dst = (totalRead < out_cap) ? (out_buf + totalRead) : &extraByte;
				size_t avail = (totalRead < out_cap)
					? static_cast<size_t>(out_cap - totalRead)
					: 1U;
				ssize_t n = read(outPipe[0], dst, avail);
				if (n > 0) {
					if (totalRead < out_cap) {
						totalRead += static_cast<uint32_t>(n);
					} else {
						exceededCap = true;
						break;
					}
				} else if (n == 0) {
					eof = true;
					break;
				} else {
					if (errno == EINTR)
						continue;
					if (errno == EAGAIN || errno == EWOULDBLOCK)
						break;
					eof = true;
					break;
				}
			}
		} else if (prc > 0 && (pfd.revents & (POLLERR | POLLNVAL)) != 0) {
			eof = true;
		}
	}
	close(outPipe[0]);

	// Reap child respecting remaining deadline; kill_team on timeout or cap overflow
	int status = 0;
	bool exitedOk = false;
	if (timedOut || exceededCap) {
		kill_team(childTid);
		while (waitpid(static_cast<pid_t>(childTid), &status, 0) < 0 && errno == EINTR) {
		}
	} else {
		for (;;) {
			pid_t w = waitpid(static_cast<pid_t>(childTid), &status, WNOHANG);
			if (w == static_cast<pid_t>(childTid)) {
				exitedOk = WIFEXITED(status) && WEXITSTATUS(status) == 0;
				break;
			}
			if (w < 0) {
				if (errno == EINTR)
					continue;
				kill_team(childTid);
				break;
			}
			if (system_time() >= deadline) {
				timedOut = true;
				kill_team(childTid);
				while (waitpid(static_cast<pid_t>(childTid), &status, 0) < 0 && errno == EINTR) {
				}
				exitedOk = false;
				break;
			}
			snooze(8000);
		}
	}

	if (feederTid >= 0) {
		status_t dummy = B_OK;
		while (wait_for_thread(feederTid, &dummy) == B_INTERRUPTED) {
		}
	}

	if (exceededCap)
		return -7;
	if (!exitedOk || timedOut)
		return -6;
	*out_len = totalRead;
	return 0;
}

// =========================================================================
// Lock Screen authentication, session lock IPC, user metadata & power actions
// =========================================================================

static bool
lock_ct_streq(const char* a, const char* b)
{
	if (a == NULL || b == NULL)
		return false;
	size_t la = strlen(a);
	size_t lb = strlen(b);
	size_t maxLen = la > lb ? la : lb;
	unsigned char diff = static_cast<unsigned char>(la ^ lb);
	for (size_t i = 0; i < maxLen; i++) {
		unsigned char ca = (i < la) ? static_cast<unsigned char>(a[i]) : 0;
		unsigned char cb = (i < lb) ? static_cast<unsigned char>(b[i]) : 0;
		diff |= static_cast<unsigned char>(ca ^ cb);
	}
	return diff == 0;
}

static std::mutex sLockAuthMutex;

enum LockHashStatus {
	LOCK_HASH_FOUND = 0,
	LOCK_HASH_NOT_CONFIGURED = 1,
	LOCK_HASH_ERROR = 2,
};

static void
lock_secure_zero(void* ptr, size_t len)
{
	volatile unsigned char* p = static_cast<volatile unsigned char*>(ptr);
	for (size_t i = 0; i < len; i++)
		p[i] = 0;
}

static LockHashStatus
lock_read_screensaver_hash(char* outBuf, size_t outCap, bool* outIsSystemMethod)
{
	if (outBuf == NULL || outCap == 0)
		return LOCK_HASH_ERROR;
	outBuf[0] = '\0';
	if (outIsSystemMethod != NULL)
		*outIsSystemMethod = false;

	BPath path;
	if (find_directory(B_USER_SETTINGS_DIRECTORY, &path) != B_OK)
		return LOCK_HASH_ERROR;
	path.Append("ScreenSaver_settings");
	int fd = open(path.Path(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
	if (fd < 0)
		return (errno == ENOENT) ? LOCK_HASH_NOT_CONFIGURED : LOCK_HASH_ERROR;

	struct stat st;
	if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)
		|| st.st_uid != getuid() || (st.st_mode & 0022) != 0
		|| st.st_size <= 0 || st.st_size > 65536) {
		close(fd);
		return LOCK_HASH_ERROR;
	}

	std::vector<uint8_t> raw(static_cast<size_t>(st.st_size));
	size_t total = 0;
	while (total < raw.size()) {
		ssize_t n = read(fd, raw.data() + total, raw.size() - total);
		if (n < 0) {
			if (errno == EINTR)
				continue;
			lock_secure_zero(raw.data(), raw.size());
			close(fd);
			return LOCK_HASH_ERROR;
		}
		if (n == 0)
			break;
		total += static_cast<size_t>(n);
	}
	close(fd);
	if (total == 0) {
		lock_secure_zero(raw.data(), raw.size());
		return LOCK_HASH_ERROR;
	}

	BMemoryIO memIo(raw.data(), total);
	BMessage settings;
	status_t uStatus = settings.Unflatten(&memIo);
	lock_secure_zero(raw.data(), raw.size());
	if (uStatus != B_OK)
		return LOCK_HASH_ERROR;

	const char* method = NULL;
	if (settings.FindString("lockmethod", &method) == B_OK
		&& method != NULL && strcmp(method, "system") == 0) {
		if (outIsSystemMethod != NULL)
			*outIsSystemMethod = true;
		return LOCK_HASH_NOT_CONFIGURED;
	}

	const char* pwHash = NULL;
	if (settings.FindString("lockpassword", &pwHash) != B_OK
		|| pwHash == NULL || pwHash[0] == '\0') {
		return LOCK_HASH_NOT_CONFIGURED;
	}
	size_t len = strlen(pwHash);
	if (len >= outCap)
		return LOCK_HASH_ERROR;
	memcpy(outBuf, pwHash, len + 1);
	return LOCK_HASH_FOUND;
}

// Returns: 0 = verified, 1 = wrong password, 2 = confirmed no password set, -1 = error
int32_t
renku_shell_verify_user_password(const char* password)
{
	if (password == NULL)
		return -1;
	size_t pwLen = strlen(password);
	if (pwLen > 256)
		return 1;

	std::lock_guard<std::mutex> guard(sLockAuthMutex);

	struct passwd pwd;
	struct passwd* result = NULL;
	char pwBuf[2048];
	int pwErr = getpwuid_r(getuid(), &pwd, pwBuf, sizeof(pwBuf), &result);
	if (pwErr != 0 || result == NULL || result->pw_name == NULL)
		return -1;

	errno = 0;
	struct spwd* sp = getspnam(result->pw_name);
	int spErr = errno;
	const char* shadowHash = NULL;
	bool shadowDefinitivelyEmpty = false;
	if (sp != NULL) {
		if (sp->sp_pwdp != NULL && sp->sp_pwdp[0] != '\0')
			shadowHash = sp->sp_pwdp;
		else
			shadowDefinitivelyEmpty = true;
	} else if (spErr != 0 && spErr != ENOENT) {
		// Fail closed on EACCES/EPERM/I/O errors.
		return -1;
	} else {
		shadowDefinitivelyEmpty = true;
	}

	if (shadowHash != NULL) {
		if (shadowHash[0] == '!' || shadowHash[0] == '*')
			return 1;
		char* computed = crypt(password, shadowHash);
		if (computed == NULL)
			return -1;
		bool ok = lock_ct_streq(computed, shadowHash);
		lock_secure_zero(computed, strlen(computed));
		return ok ? 0 : 1;
	}

	char ssHash[256];
	bool isSystemMethod = false;
	LockHashStatus ssStatus = lock_read_screensaver_hash(ssHash, sizeof(ssHash),
		&isSystemMethod);
	if (ssStatus == LOCK_HASH_ERROR) {
		lock_secure_zero(ssHash, sizeof(ssHash));
		return -1;
	}
	if (ssStatus == LOCK_HASH_FOUND) {
		char* computed = crypt(password, ssHash);
		bool ok = (computed != NULL) && lock_ct_streq(computed, ssHash);
		if (computed != NULL)
			lock_secure_zero(computed, strlen(computed));
		lock_secure_zero(ssHash, sizeof(ssHash));
		if (computed == NULL)
			return -1;
		return ok ? 0 : 1;
	}
	lock_secure_zero(ssHash, sizeof(ssHash));

	if (shadowDefinitivelyEmpty && !isSystemMethod)
		return 2;
	return -1;
}

void
renku_shell_get_user_display_name(char* out_buf, size_t out_cap)
{
	if (out_buf == NULL || out_cap == 0)
		return;
	out_buf[0] = '\0';

	struct passwd pwd;
	struct passwd* result = NULL;
	char pwBuf[2048];
	if (getpwuid_r(getuid(), &pwd, pwBuf, sizeof(pwBuf), &result) == 0
		&& result != NULL) {
		if (result->pw_gecos != NULL && result->pw_gecos[0] != '\0') {
			const char* comma = strchr(result->pw_gecos, ',');
			size_t len = comma != NULL
				? static_cast<size_t>(comma - result->pw_gecos)
				: strlen(result->pw_gecos);
			if (len > 0) {
				if (len >= out_cap)
					len = out_cap - 1;
				memcpy(out_buf, result->pw_gecos, len);
				out_buf[len] = '\0';
				return;
			}
		}
		if (result->pw_name != NULL && result->pw_name[0] != '\0') {
			snprintf(out_buf, out_cap, "%s", result->pw_name);
			return;
		}
	}
	snprintf(out_buf, out_cap, "User");
}

void
renku_shell_get_keyboard_layout(char* out_buf, size_t out_cap)
{
	if (out_buf == NULL || out_cap == 0)
		return;
	out_buf[0] = '\0';
	const char* lang = getenv("LC_ALL");
	if (lang == NULL || lang[0] == '\0')
		lang = getenv("LANG");
	if (out_cap >= 3 && lang != NULL && strlen(lang) >= 5 && lang[2] == '_') {
		out_buf[0] = lang[3];
		out_buf[1] = lang[4];
		out_buf[2] = '\0';
		return;
	}
	snprintf(out_buf, out_cap, "US");
}

int32_t
renku_shell_get_local_time(int32_t* out_wday, int32_t* out_mon,
	int32_t* out_mday, int32_t* out_hour, int32_t* out_min)
{
	if (out_wday == NULL || out_mon == NULL || out_mday == NULL
		|| out_hour == NULL || out_min == NULL) {
		return -1;
	}
	time_t now = time(NULL);
	struct tm tmBuf;
	if (localtime_r(&now, &tmBuf) == NULL)
		return -1;
	*out_wday = tmBuf.tm_wday;
	*out_mon = tmBuf.tm_mon;
	*out_mday = tmBuf.tm_mday;
	*out_hour = tmBuf.tm_hour;
	*out_min = tmBuf.tm_min;
	return 0;
}

int32_t
renku_shell_lock_session(void)
{
	typedef status_t (*lock_fn_t)(void);
	lock_fn_t fn = reinterpret_cast<lock_fn_t>(
		dlsym(RTLD_DEFAULT, "renku_lock_screen_session"));
	if (fn == NULL)
		return B_NOT_SUPPORTED;
	return fn();
}

int32_t
renku_shell_unlock_session(void)
{
	typedef status_t (*unlock_fn_t)(void);
	unlock_fn_t fn = reinterpret_cast<unlock_fn_t>(
		dlsym(RTLD_DEFAULT, "renku_unlock_screen_session"));
	if (fn == NULL)
		return B_NOT_SUPPORTED;
	return fn();
}

int32_t
renku_shell_power_action(int32_t action)
{
	const char* argv[3] = { NULL, NULL, NULL };
	if (action == 0) {
		argv[0] = "/boot/system/bin/systemsleep";
	} else if (action == 1) {
		argv[0] = "/boot/system/bin/shutdown";
		argv[1] = "-r";
	} else if (action == 2) {
		argv[0] = "/boot/system/bin/shutdown";
	} else {
		return -1;
	}

	if (access(argv[0], X_OK) != 0)
		return -1;

	pid_t pid = fork();
	if (pid < 0)
		return -1;
	if (pid == 0) {
		// Double-fork so the caller can immediately reap the intermediate
		// child without leaving zombies.
		setsid();
		pid_t grandchild = fork();
		if (grandchild < 0)
			_exit(127);
		if (grandchild > 0)
			_exit(0);

		int devnull = open("/dev/null", O_RDWR | O_CLOEXEC);
		if (devnull >= 0) {
			dup2(devnull, STDIN_FILENO);
			dup2(devnull, STDOUT_FILENO);
			dup2(devnull, STDERR_FILENO);
			if (devnull > STDERR_FILENO)
				close(devnull);
		}
		for (int fd = 3; fd < 256; fd++)
			close(fd);
		char* const cleanEnv[] = {
			const_cast<char*>("PATH=/boot/system/bin:/bin"),
			NULL
		};
		execve(argv[0], const_cast<char* const*>(argv), cleanEnv);
		_exit(127);
	}
	int status = 0;
	while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {
	}
	return (WIFEXITED(status) && WEXITSTATUS(status) == 0) ? 0 : -1;
}

} // extern "C"

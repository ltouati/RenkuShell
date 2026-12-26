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
#include <Deskbar.h>
#include <Directory.h>
#include <Drivers.h>
#include <Entry.h>
#include <InterfaceDefs.h>
#include <MediaNode.h>
#include <MediaRoster.h>
#include <Message.h>
#include <Messenger.h>
#include <Notification.h>
#include <ParameterWeb.h>
#include <Path.h>
#include <Roster.h>
#include <Screen.h>
#include <String.h>
#include <SupportDefs.h>

#include <arpa/inet.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <net/if.h>
#include <netinet/in.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/sockio.h>
#include <unistd.h>

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>

namespace {

static const char* kNotificationServerSig = "application/x-vnd.Haiku-notification_server";
static const char* kBluetoothServerSig = "application/x-vnd.Be-BTSV";
static const char* kMediaPlayerSig = "application/x-vnd.Haiku-MediaPlayer";
static const char* kTrayItemName = "RenkuShellTray";

static const uint32 kNotifGetHistory = 'nghi';
static const uint32 kNotifDismissEntry = 'ndis';
static const uint32 kNotifClearHistory = 'nclr';
static const uint32 kNotifMarkRead = 'nmrd';
static const uint32 kNotifGetDnd = 'ngdn';
static const uint32 kNotifSetDnd = 'nsdn';

static const bigtime_t kIpcTimeout = 500000; // 500 ms

// ACPI battery ioctls (matches headers/private/device/power_managment.h)
enum {
	kIoctlIdentifyDevice = B_DEVICE_OP_CODES_END + 20001,
	kIoctlGetBatteryInfo,
	kIoctlGetExtendedBatteryInfo,
};

static const uint32 kBatteryCharging = 0x02;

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

static bool
find_media_player_window(BMessenger& player, int32* outIndex, bool* outPlaying,
	char* outTitle, size_t titleCap)
{
	if (!player.IsValid())
		return false;

	// Probe up to 8 MediaPlayer windows to locate the active MainWin (skipping
	// Playlist / Info / Settings windows which do not expose IsPlaying).
	for (int32 i = 0; i < 8; ++i) {
		BMessage req(B_GET_PROPERTY);
		req.AddSpecifier("IsPlaying");
		req.AddSpecifier("Window", i);
		BMessage reply;
		bool playing = false;
		if (player.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) == B_OK
			&& reply.FindBool("result", &playing) == B_OK) {
			if (outIndex != nullptr)
				*outIndex = i;
			if (outPlaying != nullptr)
				*outPlaying = playing;
			if (outTitle != nullptr && titleCap > 0) {
				BMessage tReq(B_GET_PROPERTY);
				tReq.AddSpecifier("Title");
				tReq.AddSpecifier("Window", i);
				BMessage tReply;
				const char* title = nullptr;
				if (player.SendMessage(&tReq, &tReply, kIpcTimeout, kIpcTimeout) == B_OK
					&& tReply.FindString("result", &title) == B_OK) {
					copy_str(outTitle, titleCap, title);
				}
			}
			return true;
		}
	}
	return false;
}

} // namespace

extern "C" {

struct RenkuShellStatusRaw {
	uint8_t  wifi_connected;
	char     wifi_label[64];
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
	uint8_t  media_player_running;
	uint8_t  media_playing;
	char     media_title[96];
	uint8_t  dnd_enabled;
	uint8_t  dark_mode;
};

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

int32_t
renku_shell_query_notifications(
	uint8_t* out_dnd,
	int32_t* out_unread,
	RenkuNotifEntryCallback cb,
	void* user_data)
{
	if (out_dnd != nullptr)
		*out_dnd = 0;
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

	int32 unread = 0;
	reply.FindInt32("unread_count", &unread);
	if (out_dnd != nullptr)
		*out_dnd = dnd ? 1 : 0;
	if (out_unread != nullptr)
		*out_unread = unread;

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
renku_shell_set_dnd(uint8_t enabled)
{
	BMessenger server(kNotificationServerSig);
	if (!server.IsValid())
		return -1;

	BMessage req(kNotifSetDnd);
	req.AddBool("dnd", enabled != 0);
	BMessage reply;
	if (server.SendMessage(&req, &reply, kIpcTimeout, kIpcTimeout) != B_OK)
		return -2;
	return 0;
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
	return (server.SendMessage(&msg) == B_OK) ? 0 : -2;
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
	static SetNightShiftFn fn = reinterpret_cast<SetNightShiftFn>(
		dlsym(RTLD_DEFAULT, "_Z18set_ui_night_shiftbj"));
	if (fn == nullptr)
		return -1;
	return (fn(enabled != 0, kelvin) == B_OK) ? 0 : -2;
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

	// 2. Display brightness
	{
		BScreen screen(B_MAIN_SCREEN_ID);
		float b = 0.75f;
		if (screen.IsValid() && screen.GetBrightness(&b) == B_OK) {
			out->brightness = b;
			out->brightness_supported = 1;
		}
	}

	// 3. Night Shift (dlsym for forward/backward compatibility)
	{
		typedef bool (*GetNsEnabledFn)(void);
		typedef uint32 (*GetNsKelvinFn)(void);
		static GetNsEnabledFn getEn = reinterpret_cast<GetNsEnabledFn>(
			dlsym(RTLD_DEFAULT, "_Z22ui_night_shift_enabledv"));
		static GetNsKelvinFn getK = reinterpret_cast<GetNsKelvinFn>(
			dlsym(RTLD_DEFAULT, "_Z21ui_night_shift_kelvinv"));
		if (getEn != nullptr)
			out->night_shift_enabled = getEn() ? 1 : 0;
		if (getK != nullptr)
			out->night_shift_kelvin = getK();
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

	// 6. Active network interface + IPv4 via Haiku SIOCGIFCONF
	{
		int sock = ::socket(AF_INET, SOCK_DGRAM, 0);
		if (sock >= 0) {
			uint8_t buf[4096];
			struct ifconf ifc = {};
			ifc.ifc_len = static_cast<int>(sizeof(buf));
			ifc.ifc_buf = reinterpret_cast<caddr_t>(buf);

			if (ioctl(sock, SIOCGIFCONF, &ifc, sizeof(ifc)) == 0
				&& ifc.ifc_len > 0) {
				size_t len = static_cast<size_t>(ifc.ifc_len);
				if (len > sizeof(buf))
					len = sizeof(buf);
				size_t offset = 0;
				while (offset + sizeof(struct ifreq) <= len) {
					const auto* cur = reinterpret_cast<const struct ifreq*>(buf + offset);
					size_t step = _SIZEOF_ADDR_IFREQ(*cur);
					if (step < sizeof(struct ifreq))
						step = sizeof(struct ifreq);
					if (offset + step > len)
						break;
					offset += step;

					struct ifreq req = {};
					copy_str(req.ifr_name, sizeof(req.ifr_name), cur->ifr_name);
					if (ioctl(sock, SIOCGIFFLAGS, &req, sizeof(req)) != 0)
						continue;
					if ((req.ifr_flags & IFF_LOOPBACK) != 0)
						continue;
					if ((req.ifr_flags & IFF_UP) == 0)
						continue;

					struct ifreq addrReq = {};
					copy_str(addrReq.ifr_name, sizeof(addrReq.ifr_name), cur->ifr_name);
					if (ioctl(sock, SIOCGIFADDR, &addrReq, sizeof(addrReq)) != 0)
						continue;
					if (addrReq.ifr_addr.sa_family != AF_INET)
						continue;

					const auto* sin = reinterpret_cast<const struct sockaddr_in*>(
						&addrReq.ifr_addr);
					char ip[INET_ADDRSTRLEN] = {};
					if (inet_ntop(AF_INET, &sin->sin_addr, ip, sizeof(ip)) != nullptr) {
						out->wifi_connected = 1;
						copy_str(out->ipv4, sizeof(out->ipv4), ip);
						const char* nm = cur->ifr_name;
						if (std::strncmp(nm, "/dev/net/", 9) == 0)
							nm += 9;
						copy_str(out->wifi_label, sizeof(out->wifi_label), nm);
						break;
					}
				}
			}
			::close(sock);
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
						out->battery_charging = (info.state & kBatteryCharging) != 0 ? 1 : 0;
					}
					close(fd);
				}
			}
		}
	}

	// 8. Bluetooth & MediaPlayer running status + live playback/title state
	if (be_roster != nullptr) {
		out->bluetooth_running = be_roster->IsRunning(kBluetoothServerSig) ? 1 : 0;
		out->media_player_running = be_roster->IsRunning(kMediaPlayerSig) ? 1 : 0;
		if (out->media_player_running != 0) {
			BMessenger player(kMediaPlayerSig);
			bool playing = false;
			if (find_media_player_window(player, nullptr, &playing,
					out->media_title, sizeof(out->media_title))) {
				out->media_playing = playing ? 1 : 0;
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
	if (!find_media_player_window(player, &windowIdx, nullptr, nullptr, 0))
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

} // extern "C"

/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS Deskbar tray replicant add-on (`RenkuShellTray`).
 * Renders strictly two authentic BeOS/Haiku 3D HVIF vector icons:
 *   1. Control Center (isometric brushed-metal slider deck)
 *   2. Notification Center (glossy golden bell with live ruby numeric unread
 *      badge 1..9+ or DND prohibition slash)
 * Subscribes to notification_server (`kNotificationStateChanged`) for 0.0%
 * polling and 0.0% idle CPU. Live hover tooltips query system telemetry only
 * on pointer entry.
 */

#include <Bitmap.h>
#include <Deskbar.h>
#include <Directory.h>
#include <Drivers.h>
#include <Entry.h>
#include <FindDirectory.h>
#include <Font.h>
#include <IconUtils.h>
#include <InterfaceDefs.h>
#include <Menu.h>
#include <MenuItem.h>
#include <Message.h>
#include <Messenger.h>
#include <NetworkInterface.h>
#include <NetworkRoster.h>
#include <NodeMonitor.h>
#include <OS.h>
#include <fs_info.h>
#include <Path.h>
#include <PopUpMenu.h>
#include <Roster.h>
#include <String.h>
#include <View.h>
#include <Window.h>

#include <atomic>
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <new>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "RenkuShellIcons.h"

// ACPI battery ioctls matching headers/private/device/power_managment.h
enum {
	kTrayIoctlIdentifyDevice = B_DEVICE_OP_CODES_END + 20001,
	kTrayIoctlGetBatteryInfo,
	kTrayIoctlGetExtendedBatteryInfo,
};

struct renku_tray_acpi_bat_info {
	uint32 state;
	uint32 current_rate;
	uint32 capacity;
	uint32 voltage;
};

struct renku_tray_acpi_ext_info {
	uint32 power_unit;
	uint32 design_capacity;
	uint32 last_full_charge;
	uint32 technology;
	uint32 design_voltage;
	uint32 design_capacity_warning;
	uint32 design_capacity_low;
	uint32 capacity_granularity_1;
	uint32 capacity_granularity_2;
	char model_number[32];
	char serial_number[32];
	char type[32];
	char oem_info[32];
	uint16 revision;
	uint32 cycles;
	uint32 accuracy;
	uint32 max_sampling_time;
	uint32 min_sampling_time;
	uint32 max_average_interval;
	uint32 min_average_interval;
	uint32 swapping_capability;
};

static const char* kTrayViewName = "RenkuShellTray";
static const char* kTrayAddonSignature = "application/x-vnd.RenkuOS-ShellTray";
static const char* kNotificationServerSig = "application/x-vnd.Haiku-notification_server";

static const uint32 kNotifSubscribe = 'nsub';
static const uint32 kNotifUnsubscribe = 'nuns';
static const uint32 kNotifStateChanged = 'nsch';
static const uint32 kNotifSetDnd = 'nsdn';

static const uint32 kMsgOpenControlCenter = 'rscc';
static const uint32 kMsgOpenNotificationCenter = 'rsnc';
static const uint32 kMsgOpenLockScreen = 'rslk';
static const uint32 kMsgCustomizeControls = 'rscz';
static const uint32 kMsgDndOneHour = 'rsd1';
static const uint32 kMsgDndUntilEvening = 'rsde';
static const uint32 kMsgDndIndefinite = 'rsdi';
static const uint32 kMsgDndOff = 'rsdo';
static const uint32 kMsgOpenPluginsFolder = 'rspl';
static const uint32 kMsgRemoveFromDeskbar = 'rsrm';
static const uint32 kMsgControlTipReady = 'rstp';
static const uint32 kMsgPrivacyActiveUpdated = 'rspv';
static const uint32 kMsgOpenPrivacyPrefs = 'rspp';

static const uint32 kPrivacyEventMaskActiveChanged = (1U << 1);

static const bigtime_t kTrayIpcTimeout = 50000; // 50 ms bounded non-blocking timeout


// Lightweight localization helper reading LC_ALL/LC_MESSAGES/LANG or Haiku's
// HMF1 `Locale settings` and loading RenkuOS-Shell `.catkeys` with embedded
// English fallback (zero extra shared libraries, zero C++ exceptions).
class TrayCatalog {
public:
	TrayCatalog()
		:
		fLoaded(false)
	{
		fLang[0] = '\0';
	}

	bool Refresh()
	{
		char nextLang[8];
		_DetectLocale(nextLang);
		if (fLoaded && strcmp(fLang, nextLang) == 0)
			return false;

		fEntries.MakeEmpty();
		strlcpy(fLang, nextLang, sizeof(fLang));
		fLoaded = true;

		if (strcmp(fLang, "en") != 0) {
			BString sysPath;
			sysPath.SetToFormat(
				"/boot/system/data/locale/catalogs/application/x-vnd.RenkuOS-Shell/%s.catkeys",
				fLang);
			_LoadCatkeysFile(sysPath.String());

			BPath userData;
			if (find_directory(B_USER_DATA_DIRECTORY, &userData) == B_OK
				&& userData.Append("locale/catalogs/application/x-vnd.RenkuOS-Shell") == B_OK) {
				BString fileName;
				fileName.SetToFormat("%s.catkeys", fLang);
				if (userData.Append(fileName.String()) == B_OK)
					_LoadCatkeysFile(userData.Path());
			}
		}
		return true;
	}

	const char* Tr(const char* key) const
	{
		if (key == NULL)
			return "";
		const char* translated = NULL;
		if (fEntries.FindString(key, &translated) == B_OK
			&& translated != NULL && translated[0] != '\0') {
			return translated;
		}
		return key;
	}

private:
	static bool _IsAsciiLower(unsigned char c)
	{
		return c >= 'a' && c <= 'z';
	}

	static bool _IsAsciiUpper(unsigned char c)
	{
		return c >= 'A' && c <= 'Z';
	}

	static bool _IsAsciiAlnum(unsigned char c)
	{
		return _IsAsciiLower(c) || _IsAsciiUpper(c) || (c >= '0' && c <= '9');
	}

	static bool _SanitizeLang(const char* raw, char out[8])
	{
		strlcpy(out, "en", 8);
		if (raw == NULL)
			return false;
		while (*raw == ' ' || *raw == '\t')
			++raw;
		char buf[8];
		size_t n = 0;
		while (*raw != '\0' && *raw != '_' && *raw != '.' && *raw != '@'
			&& *raw != '-' && *raw != ' ' && *raw != '\t') {
			unsigned char c = static_cast<unsigned char>(*raw++);
			if (_IsAsciiUpper(c))
				c = static_cast<unsigned char>(c - 'A' + 'a');
			if (!_IsAsciiLower(c) || n >= 3)
				return false;
			buf[n++] = static_cast<char>(c);
		}
		if (n < 2 || n > 3)
			return false;
		buf[n] = '\0';
		strlcpy(out, buf, 8);
		return true;
	}

	static bool _ReadBoundedRegularFile(const char* path, size_t maxBytes,
		char* buf, size_t* outLen)
	{
		if (path == NULL || buf == NULL || outLen == NULL || maxBytes == 0)
			return false;
		int fd = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
		if (fd < 0)
			return false;
		struct stat st;
		memset(&st, 0, sizeof(st));
		if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)
			|| st.st_size <= 0 || static_cast<size_t>(st.st_size) > maxBytes) {
			close(fd);
			return false;
		}
		size_t total = 0;
		while (total < maxBytes) {
			ssize_t n = read(fd, buf + total, maxBytes - total);
			if (n < 0) {
				if (errno == EINTR)
					continue;
				close(fd);
				return false;
			}
			if (n == 0)
				break;
			total += static_cast<size_t>(n);
		}
		close(fd);
		buf[total] = '\0';
		*outLen = total;
		return total > 0;
	}

	static bool _ParseHaikuLocaleSettings(const unsigned char* bytes, size_t len,
		char out[8])
	{
		if (bytes == NULL || len < 16 || memcmp(bytes, "HMF1", 4) != 0)
			return false;
		static const char kNeedle[] = "language";
		const size_t needleLen = sizeof(kNeedle); // includes NUL
		size_t pos = len;
		for (size_t i = 0; i + needleLen <= len; ++i) {
			if (memcmp(bytes + i, kNeedle, needleLen) == 0) {
				pos = i;
				break;
			}
		}
		if (pos == len)
			return false;
		const unsigned char* tail = bytes + pos + needleLen;
		size_t tailLen = len - (pos + needleLen);
		size_t scanLimit = tailLen < 32 ? tailLen : 32;
		for (size_t start = 0; start < scanLimit; ++start) {
			const unsigned char* slice = tail + start;
			size_t rem = tailLen - start;
			size_t maxEnd = rem < 32 ? rem : 32;
			size_t end = 0;
			while (end < maxEnd && slice[end] != 0)
				++end;
			if (end >= 2 && end <= 16
				&& _IsAsciiLower(slice[0]) && _IsAsciiLower(slice[1])) {
				bool valid = true;
				for (size_t j = 0; j < end; ++j) {
					unsigned char c = slice[j];
					if (!_IsAsciiAlnum(c) && c != '_' && c != '-') {
						valid = false;
						break;
					}
				}
				if (valid) {
					char tag[20];
					memcpy(tag, slice, end);
					tag[end] = '\0';
					if (_SanitizeLang(tag, out))
						return true;
				}
			}
		}
		return false;
	}

	static void _DetectLocale(char out[8])
	{
		strlcpy(out, "en", 8);
		static const char* const kEnvVars[] = { "LC_ALL", "LC_MESSAGES", "LANG" };
		for (size_t i = 0; i < sizeof(kEnvVars) / sizeof(kEnvVars[0]); ++i) {
			const char* val = getenv(kEnvVars[i]);
			if (val != NULL) {
				const char* p = val;
				while (*p == ' ' || *p == '\t')
					++p;
				if (*p != '\0') {
					_SanitizeLang(p, out);
					return;
				}
			}
		}

		BString homeSettings;
		const char* home = getenv("HOME");
		if (home != NULL && home[0] == '/' && strstr(home, "..") == NULL) {
			homeSettings.SetTo(home);
			homeSettings << "/config/settings/Locale settings";
		}
		const char* candidates[2] = {
			homeSettings.Length() > 0 ? homeSettings.String() : NULL,
			"/boot/home/config/settings/Locale settings"
		};
		char* buf = new(std::nothrow) char[16385];
		if (buf == NULL)
			return;
		for (size_t i = 0; i < 2; ++i) {
			if (candidates[i] == NULL)
				continue;
			size_t len = 0;
			if (_ReadBoundedRegularFile(candidates[i], 16384, buf, &len)
				&& _ParseHaikuLocaleSettings(
					reinterpret_cast<const unsigned char*>(buf), len, out)) {
				break;
			}
		}
		delete[] buf;
	}

	void _LoadCatkeysFile(const char* path)
	{
		char* buf = new(std::nothrow) char[65537];
		if (buf == NULL)
			return;
		size_t len = 0;
		if (!_ReadBoundedRegularFile(path, 65536, buf, &len)) {
			delete[] buf;
			return;
		}
		size_t lineIdx = 0;
		char* cursor = buf;
		while (*cursor != '\0') {
			char* lineEnd = strchr(cursor, '\n');
			if (lineEnd != NULL)
				*lineEnd = '\0';
			if (lineIdx > 0 && *cursor != '\0') {
				size_t lineLen = strlen(cursor);
				if (lineLen > 0 && cursor[lineLen - 1] == '\r')
					cursor[lineLen - 1] = '\0';
				char* tab1 = strchr(cursor, '\t');
				char* tab2 = tab1 != NULL ? strchr(tab1 + 1, '\t') : NULL;
				char* tab3 = tab2 != NULL ? strchr(tab2 + 1, '\t') : NULL;
				if (tab1 != NULL && tab2 != NULL && tab3 != NULL) {
					*tab1 = '\0';
					const char* key = cursor;
					const char* val = tab3 + 1;
					if (key[0] != '\0' && val[0] != '\0')
						fEntries.SetString(key, val);
				}
			}
			++lineIdx;
			if (lineEnd == NULL)
				break;
			cursor = lineEnd + 1;
		}
		delete[] buf;
	}

	bool		fLoaded;
	char		fLang[8];
	BMessage	fEntries;
};


class _EXPORT RenkuShellTrayView : public BView {
public:
	RenkuShellTrayView(BRect frame)
		:
		BView(frame, kTrayViewName, B_FOLLOW_LEFT | B_FOLLOW_TOP,
			B_WILL_DRAW | B_SUBPIXEL_PRECISE | B_TRANSPARENT_BACKGROUND),
		fUnreadCount(0),
		fDnd(false),
		fDndUntil(0),
		fHoverHalf(0),
		fIconSize(0),
		fControlIcon(NULL),
		fNotifIcon(NULL),
		fCachedControlTip("Control Center"),
		fLastTipRefresh(0),
		fTipThread(-1),
		fTipInFlight(false),
		fPrivacyPort(-1),
		fPrivacyThread(-1),
		fPrivacyStop(false),
		fPrivacyActiveMask(0),
		fWatchingVenus(false),
		fLastDeniedAt(0),
		fLastPromptTime(0)
	{
	}

	RenkuShellTrayView(BMessage* archive)
		:
		BView(archive),
		fUnreadCount(0),
		fDnd(false),
		fDndUntil(0),
		fHoverHalf(0),
		fIconSize(0),
		fControlIcon(NULL),
		fNotifIcon(NULL),
		fCachedControlTip("Control Center"),
		fLastTipRefresh(0),
		fTipThread(-1),
		fTipInFlight(false),
		fPrivacyPort(-1),
		fPrivacyThread(-1),
		fPrivacyStop(false),
		fPrivacyActiveMask(0),
		fWatchingVenus(false),
		fLastDeniedAt(0),
		fLastPromptTime(0)
	{
	}

	virtual ~RenkuShellTrayView()
	{
		_StopPrivacyMonitor();
		_JoinTipThread();
		delete fControlIcon;
		delete fNotifIcon;
	}

	static BArchivable* Instantiate(BMessage* archive);

	virtual status_t Archive(BMessage* into, bool deep = true) const
	{
		status_t status = BView::Archive(into, deep);
		if (status != B_OK)
			return status;
		status = into->AddString("add_on", kTrayAddonSignature);
		if (status != B_OK)
			return status;
		return into->AddString("class", "RenkuShellTrayView");
	}

	virtual void AttachedToWindow()
	{
		BView::AttachedToWindow();
		SetFlags(Flags() | B_TRANSPARENT_BACKGROUND);
		SetViewColor(B_TRANSPARENT_COLOR);
		SetLowColor(B_TRANSPARENT_COLOR);
		_SubscribeNotifications(true);
		_StartPrivacyMonitor();
		_StartVenusCaptureWatch();
	}

	virtual void DetachedFromWindow()
	{
		_StopVenusCaptureWatch();
		_StopPrivacyMonitor();
		_SubscribeNotifications(false);
		_JoinTipThread();
		BView::DetachedFromWindow();
	}

	virtual void MessageReceived(BMessage* message)
	{
		switch (message->what) {
			case kNotifStateChanged:
			case B_REPLY:
			{
				bool hasState = false;
				bool dnd = false;
				int32 unread = 0;
				int64 until = 0;
				if (message->FindBool("dnd", &dnd) == B_OK) {
					fDnd = dnd;
					hasState = true;
				}
				if (message->FindInt64("dnd_until", &until) == B_OK) {
					fDndUntil = until;
					hasState = true;
				}
				if (message->FindInt32("unread_count", &unread) == B_OK) {
					fUnreadCount = unread > 0 ? unread : 0;
					hasState = true;
				}
				if (hasState) {
					if (fHoverHalf == 2)
						_UpdateToolTip(2);
					Invalidate();
				}
				break;
			}
			case kMsgControlTipReady:
			{
				const char* tipText = NULL;
				if (message->FindString("tip", &tipText) == B_OK && tipText != NULL) {
					fCachedControlTip.SetTo(tipText);
					fLastTipRefresh = system_time();
					if (fHoverHalf == 1)
						_ApplyControlToolTip();
				}
				break;
			}
			case kMsgPrivacyActiveUpdated:
			{
				uint32 nextMask = 0;
				const char* summary = NULL;
				if (message->FindUInt32("mask", &nextMask) == B_OK)
					fPrivacyActiveMask = nextMask;
				if (message->FindString("summary", &summary) == B_OK && summary != NULL)
					fPrivacyActiveSummary.SetTo(summary);
				else
					fPrivacyActiveSummary.Truncate(0);
				if (fHoverHalf == 1)
					_ApplyControlToolTip();
				Invalidate();
				break;
			}
			case kMsgOpenPrivacyPrefs:
				_LaunchPreflet("Privacy");
				break;
			case B_COLORS_UPDATED:
				SetViewColor(B_TRANSPARENT_COLOR);
				Invalidate();
				BView::MessageReceived(message);
				break;
			case B_NODE_MONITOR:
				_CheckVenusDeniedRequest(false);
				break;
			case kMsgOpenControlCenter:
				_LaunchApp("ControlCenter", NULL);
				break;
			case kMsgOpenNotificationCenter:
				_LaunchApp("NotificationCenter", NULL);
				break;
			case kMsgOpenLockScreen:
				_LaunchApp("LockScreen", NULL);
				break;
			case kMsgCustomizeControls:
				_LaunchApp("ControlCenter", "--pane=customize");
				break;
			case kMsgDndOneHour:
				_SetDnd(true, static_cast<int64>(time(NULL)) + 3600);
				break;
			case kMsgDndUntilEvening:
				_SetDnd(true, _ComputeEveningEpoch());
				break;
			case kMsgDndIndefinite:
				_SetDnd(true, 0);
				break;
			case kMsgDndOff:
				_SetDnd(false, 0);
				break;
			case kMsgOpenPluginsFolder:
				_OpenPluginsFolder();
				break;
			case kMsgRemoveFromDeskbar:
			{
				BDeskbar deskbar;
				deskbar.RemoveItem(kTrayViewName);
				break;
			}
			default:
				BView::MessageReceived(message);
				break;
		}
	}

	virtual void MouseMoved(BPoint where, uint32 transit, const BMessage*)
	{
		int nextHover = 0;
		if (transit == B_ENTERED_VIEW || transit == B_INSIDE_VIEW) {
			BRect b = Bounds();
			if (b.Contains(where))
				nextHover = (where.x < b.Width() * 0.5f) ? 1 : 2;
		}
		if (nextHover != fHoverHalf) {
			fHoverHalf = nextHover;
			_UpdateToolTip(nextHover);
			Invalidate();
		}
	}

	virtual void MouseDown(BPoint where)
	{
		int32 buttons = 0;
		if (Window() != NULL && Window()->CurrentMessage() != NULL)
			Window()->CurrentMessage()->FindInt32("buttons", &buttons);

		if ((buttons & B_SECONDARY_MOUSE_BUTTON) != 0) {
			_ShowContextMenu(ConvertToScreen(where));
			return;
		}

		BRect b = Bounds();
		if (where.x < b.Width() * 0.5f)
			_LaunchApp("ControlCenter", NULL);
		else
			_LaunchApp("NotificationCenter", NULL);
	}

	virtual void Draw(BRect)
	{
		BRect b = Bounds();
		rgb_color bg = ui_color(B_PANEL_BACKGROUND_COLOR);

		float halfW = floorf(b.Width() * 0.5f);
		BRect leftRect(b.left, b.top, b.left + halfW - 1.0f, b.bottom);
		BRect rightRect(b.left + halfW + 1.0f, b.top, b.right, b.bottom);

		float slotDim = leftRect.Width() < leftRect.Height()
			? leftRect.Width() : leftRect.Height();
		int32 iconPx = static_cast<int32>(floorf(slotDim + 0.5f));
		if (iconPx < 16)
			iconPx = 16;
		if (iconPx > 64)
			iconPx = 64;

		_EnsureIcons(iconPx);

		PushState();
		SetDrawingMode(B_OP_ALPHA);
		SetBlendingMode(B_PIXEL_ALPHA, B_ALPHA_OVERLAY);

		// Subtle translucent hover chip over Deskbar's native gradient
		if (fHoverHalf == 1 || fHoverHalf == 2) {
			BRect hr = (fHoverHalf == 1) ? leftRect : rightRect;
			rgb_color hoverFill = bg.IsDark()
				? make_color(255, 255, 255, 38)
				: make_color(0, 0, 0, 24);
			SetHighColor(hoverFill);
			FillRoundRect(hr.InsetByCopy(0.5f, 0.5f), 2.5f, 2.5f);
		}

		// Left icon: Control Center (3D BeOS isometric slider deck HVIF)
		if (fControlIcon != NULL) {
			BPoint pos(
				floorf((leftRect.left + leftRect.right + 1.0f - iconPx) * 0.5f),
				floorf((leftRect.top + leftRect.bottom + 1.0f - iconPx) * 0.5f));
			DrawBitmap(fControlIcon, pos);
			_DrawPrivacyDots(BRect(pos.x, pos.y,
				pos.x + iconPx - 1.0f, pos.y + iconPx - 1.0f));
		}

		// Right icon: Notification Center (3D BeOS golden bell HVIF)
		if (fNotifIcon != NULL) {
			BPoint pos(
				floorf((rightRect.left + rightRect.right + 1.0f - iconPx) * 0.5f),
				floorf((rightRect.top + rightRect.bottom + 1.0f - iconPx) * 0.5f));
			DrawBitmap(fNotifIcon, pos);
			_DrawNotificationOverlay(BRect(pos.x, pos.y,
				pos.x + iconPx - 1.0f, pos.y + iconPx - 1.0f));
		}

		PopState();
	}

private:
	static BBitmap* _RenderHvif(const uint8* data, size_t size, int32 iconPx)
	{
		BBitmap* bmp = new(std::nothrow) BBitmap(
			BRect(0.0f, 0.0f, iconPx - 1.0f, iconPx - 1.0f), B_RGBA32);
		if (bmp == NULL || bmp->InitCheck() != B_OK) {
			delete bmp;
			return NULL;
		}
		memset(bmp->Bits(), 0, bmp->BitsLength());
		if (BIconUtils::GetVectorIcon(data, size, bmp) != B_OK) {
			delete bmp;
			return NULL;
		}
		return bmp;
	}

	void _EnsureIcons(int32 iconPx)
	{
		if (fIconSize == iconPx && fControlIcon != NULL && fNotifIcon != NULL)
			return;
		delete fControlIcon;
		delete fNotifIcon;
		fControlIcon = _RenderHvif(kControlCenterHvif, kControlCenterHvifSize, iconPx);
		fNotifIcon = _RenderHvif(kNotificationCenterHvif, kNotificationCenterHvifSize, iconPx);
		fIconSize = iconPx;
	}

	void _DrawNotificationOverlay(BRect r)
	{
		float s = r.Width() + 1.0f;
		if (fDnd) {
			// Crisp BeOS-style prohibition slash with dark rim over golden bell
			float pad = s * 0.16f;
			BPoint p0(r.left + pad, r.top + pad);
			BPoint p1(r.right - pad, r.bottom - pad);
			SetLineMode(B_ROUND_CAP, B_ROUND_JOIN);
			SetHighColor(make_color(38, 12, 8, 220));
			SetPenSize(s >= 22.0f ? 3.8f : 3.0f);
			StrokeLine(p0, p1);
			SetHighColor(make_color(232, 42, 34, 255));
			SetPenSize(s >= 22.0f ? 2.1f : 1.6f);
			StrokeLine(p0, p1);
		} else if (fUnreadCount > 0) {
			if (s >= 18.0f) {
				// Crisp ruby-red numeric unread pill (1..9+) anchored top-right
				char badge[4];
				if (fUnreadCount >= 10)
					snprintf(badge, sizeof(badge), "9+");
				else
					snprintf(badge, sizeof(badge), "%d", static_cast<int>(fUnreadCount));

				BFont font(be_bold_font);
				float fontSize = floorf(s * 0.35f);
				if (fontSize < 8.0f)
					fontSize = 8.0f;
				if (fontSize > 12.0f)
					fontSize = 12.0f;
				font.SetSize(fontSize);
				SetFont(&font);

				font_height fh;
				font.GetHeight(&fh);
				float textW = font.StringWidth(badge);
				float pillH = ceilf(fh.ascent + fh.descent);
				if (pillH < 10.0f)
					pillH = 10.0f;
				float pillW = ceilf(textW + (fUnreadCount >= 10 ? 4.5f : 5.5f));
				if (pillW < pillH)
					pillW = pillH;

				float right = r.right + 1.0f;
				float top = r.top;
				BRect pill(right - pillW, top, right, top + pillH);
				float radius = pillH * 0.5f;
				rgb_color ruby = make_color(220, 32, 28, 255);

				SetHighColor(make_color(68, 10, 8, 240));
				FillRoundRect(pill.InsetByCopy(-0.75f, -0.75f), radius + 0.75f, radius + 0.75f);
				SetHighColor(ruby);
				FillRoundRect(pill, radius, radius);

				PushState();
				SetDrawingMode(B_OP_OVER);
				SetLowColor(ruby);
				SetHighColor(make_color(255, 255, 255, 255));
				float tx = floorf(pill.left + (pill.Width() - textW) * 0.5f + 0.5f);
				float ty = floorf(pill.top + (pill.Height() + fh.ascent - fh.descent) * 0.5f);
				DrawString(badge, BPoint(tx, ty));
				PopState();
			} else {
				// Compact ruby dot with specular spot on 16px Deskbar height
				float rad = s * 0.20f;
				if (rad < 2.8f)
					rad = 2.8f;
				BPoint c(r.right - rad - 0.5f, r.top + rad + 0.5f);
				SetHighColor(make_color(68, 10, 8, 235));
				FillEllipse(c, rad + 0.9f, rad + 0.9f);
				SetHighColor(make_color(228, 38, 32, 255));
				FillEllipse(c, rad, rad);
				SetHighColor(make_color(255, 225, 220, 215));
				FillEllipse(BPoint(c.x - rad * 0.32f, c.y - rad * 0.32f),
					rad * 0.34f, rad * 0.34f);
			}
		}
	}

	static bool _ReadAcOnline(bool* outOnline)
	{
		DIR* dir = opendir("/dev/power/acpi_ac");
		if (dir == NULL)
			return false;
		bool ok = false;
		struct dirent* ent = NULL;
		while ((ent = readdir(dir)) != NULL) {
			if (ent->d_name[0] == '.')
				continue;
			BString path("/dev/power/acpi_ac/");
			path << ent->d_name;
			int fd = open(path.String(), O_RDONLY | O_NONBLOCK | O_CLOEXEC);
			if (fd >= 0) {
				uint8 byte = 0;
				if (read(fd, &byte, 1) == 1) {
					if (outOnline != NULL)
						*outOnline = (byte != 0);
					ok = true;
				}
				close(fd);
			}
			if (ok)
				break;
		}
		closedir(dir);
		return ok;
	}

	static bool _ReadBatterySummary(BString& out, const TrayCatalog& catalog)
	{
		DIR* dir = opendir("/dev/power/acpi_battery");
		if (dir == NULL)
			return false;
		bool found = false;
		struct dirent* ent = NULL;
		while ((ent = readdir(dir)) != NULL) {
			if (ent->d_name[0] == '.')
				continue;
			BString path("/dev/power/acpi_battery/");
			path << ent->d_name;
			int fd = open(path.String(), O_RDONLY | O_NONBLOCK | O_CLOEXEC);
			if (fd < 0)
				continue;
			renku_tray_acpi_bat_info info;
			renku_tray_acpi_ext_info ext;
			memset(&info, 0, sizeof(info));
			memset(&ext, 0, sizeof(ext));
			if (ioctl(fd, kTrayIoctlGetBatteryInfo, &info, sizeof(info)) == 0
				&& ioctl(fd, kTrayIoctlGetExtendedBatteryInfo, &ext, sizeof(ext)) == 0) {
				uint32 full = ext.last_full_charge > 0 ? ext.last_full_charge
					: ext.design_capacity;
				if (full > 0 && full != 0xffffffffU && info.capacity != 0xffffffffU) {
					uint64 pct = (static_cast<uint64>(info.capacity) * 100ULL)
						/ static_cast<uint64>(full);
					if (pct > 100ULL)
						pct = 100ULL;
					bool acOnline = false;
					bool charging = _ReadAcOnline(&acOnline)
						? (acOnline && (info.state & 0x01) == 0)
						: ((info.state & 0x02) != 0);
					if (charging) {
						out.SetToFormat("%s %u%% (%s)", catalog.Tr("Battery"),
							static_cast<unsigned>(pct), catalog.Tr("Charging"));
					} else {
						out.SetToFormat("%s %u%%", catalog.Tr("Battery"),
							static_cast<unsigned>(pct));
					}
					found = true;
				}
			}
			close(fd);
			if (found)
				break;
		}
		closedir(dir);
		return found;
	}

	static bool _ReadNetworkSummary(BString& out, const TrayCatalog& catalog)
	{
		BNetworkRoster& roster = BNetworkRoster::Default();
		BNetworkInterface iface;
		uint32 cookie = 0;
		while (roster.GetNextInterface(&cookie, iface) == B_OK) {
			uint32 flags = iface.Flags();
			if ((flags & IFF_LOOPBACK) != 0)
				continue;
			if ((flags & (IFF_UP | IFF_LINK)) == (IFF_UP | IFF_LINK)) {
				const char* name = iface.Name();
				bool isWifi = name != NULL && (strstr(name, "wifi") != NULL
					|| strstr(name, "wlan") != NULL
					|| strstr(name, "iwl") != NULL
					|| strstr(name, "air") != NULL);
				out.SetTo(catalog.Tr(isWifi ? "Wi-Fi Connected" : "Ethernet Connected"));
				return true;
			}
		}
		out.SetTo(catalog.Tr("Offline"));
		return false;
	}

	struct TipWorkerArg {
		BMessenger target;
		std::atomic<bool>* inFlight;
	};

	static int32 _ControlTipWorker(void* raw)
	{
		TipWorkerArg* arg = static_cast<TipWorkerArg*>(raw);
		if (arg != NULL) {
			TrayCatalog catalog;
			catalog.Refresh();
			BString tip(catalog.Tr("Control Center"));
			tip << "\n";
			BString net;
			_ReadNetworkSummary(net, catalog);
			tip << net;
			BString bat;
			if (_ReadBatterySummary(bat, catalog))
				tip << " · " << bat;
			BMessage reply(kMsgControlTipReady);
			reply.AddString("tip", tip);
			if (arg->target.IsValid())
				arg->target.SendMessage(&reply, static_cast<BHandler*>(NULL), kTrayIpcTimeout);
			if (arg->inFlight != NULL)
				arg->inFlight->store(false, std::memory_order_release);
			delete arg;
		}
		return 0;
	}

	void _JoinTipThread()
	{
		if (fTipThread >= 0 && fTipThread != find_thread(NULL)) {
			status_t dummy = B_OK;
			while (wait_for_thread(fTipThread, &dummy) == B_INTERRUPTED) {
			}
		}
		fTipThread = -1;
	}

	void _TriggerAsyncControlTipRefresh()
	{
		bigtime_t now = system_time();
		if (fLastTipRefresh > 0 && (now - fLastTipRefresh) < 5000000LL)
			return;
		if (fTipInFlight.load(std::memory_order_acquire))
			return;
		if (fTipThread >= 0)
			_JoinTipThread();
		bool expected = false;
		if (!fTipInFlight.compare_exchange_strong(expected, true,
				std::memory_order_acq_rel)) {
			return;
		}
		TipWorkerArg* arg = new(std::nothrow) TipWorkerArg{ BMessenger(this), &fTipInFlight };
		if (arg == NULL || !arg->target.IsValid()) {
			delete arg;
			fTipInFlight.store(false, std::memory_order_release);
			return;
		}
		thread_id tid = spawn_thread(_ControlTipWorker, "renku_tray_tip",
			B_LOW_PRIORITY, arg);
		if (tid < 0 || resume_thread(tid) != B_OK) {
			if (tid >= 0)
				kill_thread(tid);
			delete arg;
			fTipInFlight.store(false, std::memory_order_release);
			return;
		}
		fTipThread = tid;
	}

	void _UpdateToolTip(int hoverHalf)
	{
		bool localeChanged = fCatalog.Refresh();
		if (localeChanged) {
			fCachedControlTip.SetTo(fCatalog.Tr("Control Center"));
			fLastTipRefresh = 0;
		}
		if (hoverHalf == 1) {
			_ApplyControlToolTip();
			_TriggerAsyncControlTipRefresh();
		} else if (hoverHalf == 2) {
			BString tip(fCatalog.Tr("Notification Center"));
			tip << "\n";
			if (fDnd) {
				if (fDndUntil > 0) {
					int64 nowSec = static_cast<int64>(time(NULL));
					if (fDndUntil > nowSec) {
						int64 rem = fDndUntil - nowSec;
						if (rem > 60) {
							static const int64 kMaxDisplayRemSecs = 365LL * 24LL * 3600LL;
							if (rem > kMaxDisplayRemSecs)
								rem = kMaxDisplayRemSecs;
							int mins = static_cast<int>((rem + 59) / 60);
							if (mins >= 60) {
								tip << fCatalog.Tr("Do Not Disturb") << " (" << (mins / 60)
									<< "h " << (mins % 60) << "m " << fCatalog.Tr("left") << ")";
							} else {
								tip << fCatalog.Tr("Do Not Disturb") << " (" << mins << "m "
									<< fCatalog.Tr("left") << ")";
							}
						} else {
							tip << fCatalog.Tr("Do Not Disturb");
						}
					} else {
						tip << fCatalog.Tr("Do Not Disturb");
					}
				} else {
					tip << fCatalog.Tr("Do Not Disturb");
				}
			} else if (fUnreadCount > 0) {
				tip << fUnreadCount << " "
					<< fCatalog.Tr(fUnreadCount == 1 ? "unread notification"
						: "unread notifications");
			} else {
				tip << fCatalog.Tr("All caught up");
			}
			SetToolTip(tip.String());
		} else {
			SetToolTip(static_cast<const char*>(NULL));
		}
	}

	void _SubscribeNotifications(bool subscribe)
	{
		BMessenger server(kNotificationServerSig);
		if (!server.IsValid())
			return;

		BMessage req(subscribe ? kNotifSubscribe : kNotifUnsubscribe);
		req.AddMessenger("target", BMessenger(this));
		if (subscribe) {
			// Non-blocking async subscription: reply arrives asynchronously as
			// B_REPLY in MessageReceived(), never blocking Deskbar's window thread.
			server.SendMessage(&req, static_cast<BHandler*>(this), kTrayIpcTimeout);
		} else {
			server.SendMessage(&req, static_cast<BHandler*>(NULL), kTrayIpcTimeout);
		}
	}

	static int64 _ComputeEveningEpoch()
	{
		time_t now = time(NULL);
		struct tm lt;
		memset(&lt, 0, sizeof(lt));
		if (localtime_r(&now, &lt) == NULL)
			return static_cast<int64>(now) + 3600;
		int curMins = lt.tm_hour * 60 + lt.tm_min;
		int targetMins = 19 * 60;
		int deltaMins = (curMins < targetMins)
			? (targetMins - curMins)
			: (24 * 60 - curMins + targetMins);
		return static_cast<int64>(now) + static_cast<int64>(deltaMins) * 60;
	}

	void _SetDnd(bool enabled, int64 dndUntil)
	{
		BMessenger server(kNotificationServerSig);
		if (server.IsValid()) {
			BMessage req(kNotifSetDnd);
			req.AddBool("dnd", enabled);
			if (enabled && dndUntil > 0)
				req.AddInt64("dnd_until", dndUntil);
			server.SendMessage(&req, static_cast<BHandler*>(NULL), kTrayIpcTimeout);
		}
	}

	static bool _IsSafeExecutable(const char* path)
	{
		if (path == NULL || path[0] != '/')
			return false;
		const char* lastSlash = strrchr(path, '/');
		if (lastSlash == NULL || lastSlash == path)
			return false;
		BString parentDir(path, static_cast<int32>(lastSlash - path));
		struct stat pSt;
		memset(&pSt, 0, sizeof(pSt));
		uid_t euid = geteuid();
		if (lstat(parentDir.String(), &pSt) != 0
			|| S_ISLNK(pSt.st_mode) || !S_ISDIR(pSt.st_mode)
			|| (pSt.st_uid != 0 && pSt.st_uid != euid)
			|| (pSt.st_mode & 0022) != 0) {
			return false;
		}
		struct stat st;
		memset(&st, 0, sizeof(st));
		if (lstat(path, &st) != 0 || S_ISLNK(st.st_mode) || !S_ISREG(st.st_mode))
			return false;
		if (st.st_uid != 0 && st.st_uid != euid)
			return false;
		return (st.st_mode & 0111) != 0
			&& (st.st_mode & 0022) == 0
			&& (st.st_mode & 06000) == 0;
	}

	void _LaunchApp(const char* appName, const char* optArg)
	{
		if (be_roster == NULL || appName == NULL || appName[0] == '\0'
			|| strchr(appName, '/') != NULL) {
			return;
		}
		BString sysPath("/boot/system/apps/");
		sysPath << appName;

		BString userPath;
		BPath userAppsDir;
		if (find_directory(B_USER_APPS_DIRECTORY, &userAppsDir) == B_OK
			&& userAppsDir.Append(appName) == B_OK) {
			userPath.SetTo(userAppsDir.Path());
		} else {
			userPath.SetTo("/boot/home/config/apps/");
			userPath << appName;
		}

		const char* target = NULL;
		if (_IsSafeExecutable(sysPath.String()))
			target = sysPath.String();
		else if (_IsSafeExecutable(userPath.String()))
			target = userPath.String();
		else
			return;

		entry_ref ref;
		if (get_ref_for_path(target, &ref) != B_OK)
			return;
		if (optArg != NULL) {
			const char* argv[1] = { optArg };
			be_roster->Launch(&ref, 1, argv);
		} else {
			be_roster->Launch(&ref);
		}
	}

	void _OpenPluginsFolder()
	{
		if (be_roster == NULL)
			return;
		BPath basePath;
		if (find_directory(B_USER_NONPACKAGED_ADDONS_DIRECTORY, &basePath) != B_OK)
			return;
		if (basePath.Append("RenkuShell") != B_OK)
			return;

		create_directory(basePath.Path(), 0700);
		struct stat st;
		memset(&st, 0, sizeof(st));
		if (lstat(basePath.Path(), &st) != 0 || !S_ISDIR(st.st_mode))
			return;

		static const char* const kSubdirs[] = { "ControlCenter", "Today", "Notifications" };
		for (size_t i = 0; i < sizeof(kSubdirs) / sizeof(kSubdirs[0]); ++i) {
			BPath sub(basePath);
			if (sub.Append(kSubdirs[i]) == B_OK)
				create_directory(sub.Path(), 0700);
		}

		const char* argv[1] = { basePath.Path() };
		be_roster->Launch("application/x-vnd.Be-TRAK", 1, argv);
	}

	static BMenuItem* _AddMenuItem(BMenu* menu, const char* label, uint32 what,
		bool marked = false)
	{
		if (menu == NULL)
			return NULL;
		BMessage* msg = new(std::nothrow) BMessage(what);
		if (msg == NULL)
			return NULL;
		BMenuItem* item = new(std::nothrow) BMenuItem(label, msg);
		if (item == NULL) {
			delete msg;
			return NULL;
		}
		if (marked)
			item->SetMarked(true);
		if (!menu->AddItem(item)) {
			delete item;
			return NULL;
		}
		return item;
	}

	void _ShowContextMenu(BPoint screenWhere)
	{
		fCatalog.Refresh();
		BPopUpMenu* menu = new(std::nothrow) BPopUpMenu("RenkuShellTrayMenu", false, false);
		if (menu == NULL)
			return;
		menu->SetAsyncAutoDestruct(true);
		_AddMenuItem(menu, fCatalog.Tr("Control Center"), kMsgOpenControlCenter);
		_AddMenuItem(menu, fCatalog.Tr("Notification Center"), kMsgOpenNotificationCenter);
		_AddMenuItem(menu, fCatalog.Tr("Privacy Preferences…"), kMsgOpenPrivacyPrefs);
		_AddMenuItem(menu, fCatalog.Tr("Lock Screen"), kMsgOpenLockScreen);
		_AddMenuItem(menu, fCatalog.Tr("Customize Control Center…"), kMsgCustomizeControls);
		menu->AddSeparatorItem();

		BMenu* dndMenu = new(std::nothrow) BMenu(fCatalog.Tr("Do Not Disturb"));
		if (dndMenu != NULL) {
			_AddMenuItem(dndMenu, fCatalog.Tr("For 1 Hour"), kMsgDndOneHour);
			_AddMenuItem(dndMenu, fCatalog.Tr("Until Evening (19:00)"), kMsgDndUntilEvening);
			_AddMenuItem(dndMenu, fCatalog.Tr("Until Turned Off"), kMsgDndIndefinite,
				fDnd && fDndUntil <= 0);
			dndMenu->AddSeparatorItem();
			_AddMenuItem(dndMenu, fCatalog.Tr("Turn Off"), kMsgDndOff, !fDnd);
			dndMenu->SetTargetForItems(this);
			if (!menu->AddItem(dndMenu))
				delete dndMenu;
		}

		menu->AddSeparatorItem();
		_AddMenuItem(menu, fCatalog.Tr("Open Plugins Folder"), kMsgOpenPluginsFolder);
		_AddMenuItem(menu, fCatalog.Tr("Remove from Deskbar"), kMsgRemoveFromDeskbar);
		menu->SetTargetForItems(this);
		menu->Go(screenWhere, true, true, true);
	}

	static bool _IsValidTrustedAppPath(const char* path)
	{
		if (path == NULL || path[0] != '/')
			return false;
		static const char* const kPrefixes[] = {
			"/boot/system/apps/",
			"/boot/system/non-packaged/apps/",
			"/boot/home/config/apps/",
			"/boot/home/config/non-packaged/apps/",
		};
		bool ok = false;
		for (size_t i = 0; i < sizeof(kPrefixes) / sizeof(kPrefixes[0]); ++i) {
			size_t plen = strlen(kPrefixes[i]);
			if (strncmp(path, kPrefixes[i], plen) == 0 && path[plen] != '\0') {
				ok = true;
				break;
			}
		}
		if (!ok)
			return false;
		if (strstr(path, "..") != NULL || strstr(path, "//") != NULL)
			return false;
		for (const char* p = path; *p != '\0'; ++p) {
			unsigned char ch = static_cast<unsigned char>(*p);
			if (ch < 0x20 || ch == 0x7F)
				return false;
		}
		return true;
	}

	static bool _ReadNewestDeniedCapture(char* pathOut, size_t pathCap, uint64* atOut)
	{
		if (pathOut == NULL || pathCap < 2 || atOut == NULL)
			return false;
		pathOut[0] = '\0';
		*atOut = 0;

		int dirFd = open("/var/run/venus",
			O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
		if (dirFd < 0)
			return false;
		struct stat dst;
		if (fstat(dirFd, &dst) != 0 || !S_ISDIR(dst.st_mode)
			|| dst.st_uid != 0 || (dst.st_mode & 0022) != 0) {
			close(dirFd);
			return false;
		}
		int fd = openat(dirFd, "capture_state.json",
			O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
		close(dirFd);
		if (fd < 0)
			return false;
		struct stat st;
		if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)
			|| st.st_uid != 0 || st.st_size <= 0 || st.st_size > 16384) {
			close(fd);
			return false;
		}
		char buf[16385];
		ssize_t n = read(fd, buf, sizeof(buf) - 1);
		close(fd);
		if (n <= 0)
			return false;
		buf[n] = '\0';

		const char* den = strstr(buf, "\"recent_denied\":[");
		if (den == NULL)
			return false;
		const char* pKey = strstr(den, "\"path\":\"");
		if (pKey == NULL)
			return false;
		pKey += 8;
		size_t outIdx = 0;
		while (*pKey != '\0' && *pKey != '"' && outIdx + 1 < pathCap) {
			if (*pKey == '\\' && pKey[1] != '\0')
				++pKey;
			pathOut[outIdx++] = *pKey++;
		}
		if (*pKey != '"' || outIdx == 0)
			return false;
		pathOut[outIdx] = '\0';

		const char* atKey = strstr(pKey, "\"at\":");
		if (atKey == NULL)
			return false;
		atKey += 5;
		*atOut = static_cast<uint64>(strtoull(atKey, NULL, 10));
		return _IsValidTrustedAppPath(pathOut);
	}

	void _ApplyControlToolTip()
	{
		if (fPrivacyActiveSummary.Length() > 0) {
			BString combined(fCachedControlTip);
			combined << "\n" << fPrivacyActiveSummary;
			SetToolTip(combined.String());
		} else {
			SetToolTip(fCachedControlTip.String());
		}
	}

	void _DrawPrivacyDots(BRect r)
	{
		if (fPrivacyActiveMask == 0)
			return;
		// Up to 3 crisp colored dots (green=Camera, orange=Mic, purple=Screen)
		rgb_color colors[3];
		int count = 0;
		if ((fPrivacyActiveMask & (1U << 2)) != 0)
			colors[count++] = make_color(52, 199, 89, 255); // Camera (green)
		if ((fPrivacyActiveMask & (1U << 1)) != 0)
			colors[count++] = make_color(255, 149, 0, 255); // Microphone (orange)
		if ((fPrivacyActiveMask & (1U << 0)) != 0)
			colors[count++] = make_color(175, 82, 222, 255); // Screen (purple)
		if (count == 0)
			return;

		float rad = r.Width() >= 20.0f ? 2.6f : 2.1f;
		float step = rad * 2.0f + 1.5f;
		float cx = r.right - rad - 0.5f;
		float cy = r.top + rad + 0.5f;
		for (int i = 0; i < count; ++i) {
			BPoint c(cx - static_cast<float>(i) * step, cy);
			SetHighColor(make_color(20, 20, 24, 230));
			FillEllipse(c, rad + 0.8f, rad + 0.8f);
			SetHighColor(colors[i]);
			FillEllipse(c, rad, rad);
		}
	}

	void _LaunchPreflet(const char* prefName)
	{
		if (be_roster == NULL || prefName == NULL || strchr(prefName, '/') != NULL)
			return;
		BString path("/boot/system/preferences/");
		path << prefName;
		if (!_IsSafeExecutable(path.String()))
			return;
		entry_ref ref;
		if (get_ref_for_path(path.String(), &ref) == B_OK)
			be_roster->Launch(&ref);
	}

	struct PrivacyMonitorArg {
		BMessenger target;
		port_id port;
		std::atomic<bool>* stopFlag;
	};

	static void _ParseActivePrivacyJson(const char* json, uint32* outMask, BString& outSummary)
	{
		*outMask = 0;
		outSummary.Truncate(0);
		if (json == NULL)
			return;
		const char* active = strstr(json, "\"active\":[");
		if (active == NULL)
			return;
		active += 10;
		const char* end = strchr(active, ']');
		if (end == NULL)
			return;

		BString camApps, micApps, scrApps;
		const char* cur = active;
		while (cur < end) {
			const char* objStart = strchr(cur, '{');
			if (objStart == NULL || objStart >= end)
				break;
			const char* objEnd = strchr(objStart, '}');
			if (objEnd == NULL || objEnd > end)
				break;

			BString chunk(objStart, static_cast<int32>(objEnd - objStart + 1));
			BString appName;
			int32 pPos = chunk.FindFirst("\"path\":\"");
			if (pPos >= 0) {
				int32 pStart = pPos + 8;
				int32 pEnd = chunk.FindFirst('"', pStart);
				if (pEnd > pStart) {
					BString full;
					chunk.CopyInto(full, pStart, pEnd - pStart);
					int32 slash = full.FindLast('/');
					if (slash >= 0 && slash + 1 < full.Length())
						full.CopyInto(appName, slash + 1, full.Length() - slash - 1);
					else
						appName = full;
				}
			}

			if (chunk.FindFirst("\"capability\":\"camera\"") >= 0) {
				*outMask |= (1U << 2);
				if (appName.Length() > 0 && camApps.FindFirst(appName) < 0) {
					if (camApps.Length() > 0) camApps << ", ";
					camApps << appName;
				}
			} else if (chunk.FindFirst("\"capability\":\"microphone\"") >= 0) {
				*outMask |= (1U << 1);
				if (appName.Length() > 0 && micApps.FindFirst(appName) < 0) {
					if (micApps.Length() > 0) micApps << ", ";
					micApps << appName;
				}
			} else if (chunk.FindFirst("\"capability\":\"screen_recording\"") >= 0) {
				*outMask |= (1U << 0);
				if (appName.Length() > 0 && scrApps.FindFirst(appName) < 0) {
					if (scrApps.Length() > 0) scrApps << ", ";
					scrApps << appName;
				}
			}
			cur = objEnd + 1;
		}

		if (camApps.Length() > 0)
			outSummary << "Camera: " << camApps;
		if (micApps.Length() > 0) {
			if (outSummary.Length() > 0) outSummary << "\n";
			outSummary << "Microphone: " << micApps;
		}
		if (scrApps.Length() > 0) {
			if (outSummary.Length() > 0) outSummary << "\n";
			outSummary << "Screen Recording: " << scrApps;
		}
	}

	static bool _IsTrustedSystemPackageFile(const char* path)
	{
		struct stat st;
		if (lstat(path, &st) != 0 || !S_ISREG(st.st_mode))
			return false;
		if (st.st_uid != 0 || (st.st_mode & 0022) != 0)
			return false;
		struct stat sysSt;
		if (stat("/boot/system", &sysSt) != 0 || st.st_dev != sysSt.st_dev)
			return false;
		fs_info fsInfo;
		if (fs_stat_dev(st.st_dev, &fsInfo) != B_OK)
			return false;
		return (fsInfo.flags & B_FS_IS_READONLY) != 0;
	}

	static int32 _PrivacyMonitorWorker(void* raw)
	{
		PrivacyMonitorArg* arg = static_cast<PrivacyMonitorArg*>(raw);
		if (arg == NULL)
			return 0;

		typedef status_t (*FnPing)(bigtime_t);
		typedef status_t (*FnSubscribe)(port_id, uint32);
		typedef status_t (*FnUnsubscribe)(port_id);
		typedef status_t (*FnListState)(char*, size_t, size_t*);
		typedef bool (*FnIsVerifiedServerTeam)(team_id);

		static const char* const kSystemLibPrivacy = "/boot/system/lib/libprivacy.so";
		if (!_IsTrustedSystemPackageFile(kSystemLibPrivacy)) {
			delete arg;
			return 0;
		}
		void* lib = dlopen(kSystemLibPrivacy, RTLD_LAZY | RTLD_LOCAL);
		if (lib == NULL) {
			delete arg;
			return 0;
		}
		FnPing fnPing = reinterpret_cast<FnPing>(dlsym(lib, "privacy_ping"));
		if (fnPing != NULL && fnPing(1000000LL) == B_UNSUPPORTED) {
			dlclose(lib);
			delete arg;
			return 0;
		}
		FnSubscribe fnSub = reinterpret_cast<FnSubscribe>(dlsym(lib, "privacy_subscribe"));
		FnUnsubscribe fnUnsub = reinterpret_cast<FnUnsubscribe>(dlsym(lib, "privacy_unsubscribe"));
		FnListState fnList = reinterpret_cast<FnListState>(dlsym(lib, "privacy_list_state_json"));
		FnIsVerifiedServerTeam fnVerifyTeam = reinterpret_cast<FnIsVerifiedServerTeam>(
			dlsym(lib, "privacy_is_verified_server_team"));
		if (fnSub == NULL || fnUnsub == NULL || fnList == NULL) {
			dlclose(lib);
			delete arg;
			return 0;
		}

		static const size_t kJsonBufSize = 240 * 1024;
		char* jsonBuf = new(std::nothrow) char[kJsonBufSize];
		if (jsonBuf == NULL) {
			dlclose(lib);
			delete arg;
			return 0;
		}

		auto publishSnapshot = [&]() {
			size_t outLen = 0;
			if (fnList(jsonBuf, kJsonBufSize, &outLen) == B_OK) {
				uint32 mask = 0;
				BString summary;
				_ParseActivePrivacyJson(jsonBuf, &mask, summary);
				BMessage msg(kMsgPrivacyActiveUpdated);
				msg.AddUInt32("mask", mask);
				msg.AddString("summary", summary);
				if (arg->target.IsValid())
					arg->target.SendMessage(&msg, static_cast<BHandler*>(NULL), kTrayIpcTimeout);
			}
		};

		status_t initSub = fnSub(arg->port, kPrivacyEventMaskActiveChanged);
		if (initSub == B_UNSUPPORTED) {
			delete[] jsonBuf;
			dlclose(lib);
			delete arg;
			return 0;
		}
		if (initSub == B_OK)
			publishSnapshot();

		char scratch[512];
		while (!arg->stopFlag->load(std::memory_order_acquire)) {
			port_message_info msgInfo;
			status_t infoStatus = get_port_message_info_etc(arg->port, &msgInfo,
				B_RELATIVE_TIMEOUT, 30000000LL);
			if (infoStatus == B_INTERRUPTED)
				continue;
			if (infoStatus == B_TIMED_OUT) {
				// Re-subscribe idempotently in case privacy_server restarted
				if (fnSub(arg->port, kPrivacyEventMaskActiveChanged) == B_UNSUPPORTED)
					break;
				continue;
			}
			if (infoStatus != B_OK)
				break;

			int32 code = 0;
			ssize_t n = read_port_etc(arg->port, &code, scratch, sizeof(scratch),
				B_RELATIVE_TIMEOUT, 0);
			if (n == B_INTERRUPTED || n == B_TIMED_OUT)
				continue;
			if (n < 0)
				break;
			if (fnVerifyTeam != NULL && !fnVerifyTeam(msgInfo.sender_team))
				continue;
			publishSnapshot();
		}

		fnUnsub(arg->port);
		delete[] jsonBuf;
		dlclose(lib);
		delete arg;
		return 0;
	}

	void _StartPrivacyMonitor()
	{
		if (fPrivacyThread >= 0)
			return;
		fPrivacyStop.store(false, std::memory_order_release);
		fPrivacyPort = create_port(16, "renku_tray_privacy");
		if (fPrivacyPort < 0)
			return;
		PrivacyMonitorArg* arg = new(std::nothrow) PrivacyMonitorArg{
			BMessenger(this), fPrivacyPort, &fPrivacyStop
		};
		if (arg == NULL || !arg->target.IsValid()) {
			delete arg;
			delete_port(fPrivacyPort);
			fPrivacyPort = -1;
			return;
		}
		fPrivacyThread = spawn_thread(_PrivacyMonitorWorker, "renku_tray_privacy",
			B_LOW_PRIORITY, arg);
		if (fPrivacyThread < 0 || resume_thread(fPrivacyThread) != B_OK) {
			if (fPrivacyThread >= 0)
				kill_thread(fPrivacyThread);
			fPrivacyThread = -1;
			delete arg;
			delete_port(fPrivacyPort);
			fPrivacyPort = -1;
		}
	}

	void _StopPrivacyMonitor()
	{
		fPrivacyStop.store(true, std::memory_order_release);
		if (fPrivacyPort >= 0)
			close_port(fPrivacyPort);
		if (fPrivacyThread >= 0 && fPrivacyThread != find_thread(NULL)) {
			status_t dummy = B_OK;
			while (wait_for_thread(fPrivacyThread, &dummy) == B_INTERRUPTED) {
			}
		}
		fPrivacyThread = -1;
		if (fPrivacyPort >= 0) {
			delete_port(fPrivacyPort);
			fPrivacyPort = -1;
		}
	}

	void _StartVenusCaptureWatch()
	{
		_CheckVenusDeniedRequest(true);
		BEntry dirEntry("/var/run/venus", false);
		if (dirEntry.InitCheck() == B_OK && dirEntry.IsDirectory()
			&& dirEntry.GetNodeRef(&fVenusDirRef) == B_OK) {
			if (watch_node(&fVenusDirRef, B_WATCH_DIRECTORY, this) == B_OK)
				fWatchingVenus = true;
		}
	}

	void _StopVenusCaptureWatch()
	{
		if (fWatchingVenus) {
			stop_watching(this);
			fWatchingVenus = false;
		}
	}

	void _CheckVenusDeniedRequest(bool seedOnly)
	{
		char appPath[512];
		uint64 atSec = 0;
		if (!_ReadNewestDeniedCapture(appPath, sizeof(appPath), &atSec))
			return;
		if (seedOnly) {
			fLastDeniedAt = atSec;
			return;
		}
		if (atSec <= fLastDeniedAt)
			return;
		bigtime_t nowUs = system_time();
		if (fLastPromptedApp == appPath
			&& (nowUs - fLastPromptTime) < 30 * 1000 * 1000LL) {
			fLastDeniedAt = atSec;
			return;
		}
		fLastDeniedAt = atSec;
		fLastPromptedApp.SetTo(appPath);
		fLastPromptTime = nowUs;

		BEntry prefEntry("/boot/system/preferences/Privacy", false);
		entry_ref ref;
		if (be_roster == NULL || prefEntry.InitCheck() != B_OK
			|| !prefEntry.Exists() || prefEntry.GetRef(&ref) != B_OK) {
			return;
		}
		const char* argv[3] = { "--prompt", "--app", appPath };
		be_roster->Launch(&ref, 3, argv);
	}

	int32		fUnreadCount;
	bool		fDnd;
	int64		fDndUntil;
	int			fHoverHalf;
	int32		fIconSize;
	BBitmap*	fControlIcon;
	BBitmap*	fNotifIcon;
	BString		fCachedControlTip;
	bigtime_t	fLastTipRefresh;
	thread_id	fTipThread;
	std::atomic<bool> fTipInFlight;
	port_id		fPrivacyPort;
	thread_id	fPrivacyThread;
	std::atomic<bool> fPrivacyStop;
	uint32		fPrivacyActiveMask;
	BString		fPrivacyActiveSummary;
	node_ref	fVenusDirRef;
	bool		fWatchingVenus;
	uint64		fLastDeniedAt;
	BString		fLastPromptedApp;
	bigtime_t	fLastPromptTime;
	TrayCatalog	fCatalog;
};


BArchivable*
RenkuShellTrayView::Instantiate(BMessage* archive)
{
	if (!validate_instantiation(archive, "RenkuShellTrayView"))
		return NULL;
	return new(std::nothrow) RenkuShellTrayView(archive);
}


extern "C" _EXPORT BView*
instantiate_deskbar_item(float maxWidth, float maxHeight)
{
	float h = maxHeight >= 16.0f ? maxHeight : 16.0f;
	float w = ceilf(h * 2.0f + 5.0f);
	if (maxWidth > 0.0f && w > maxWidth)
		w = maxWidth;
	return new(std::nothrow) RenkuShellTrayView(
		BRect(0.0f, 0.0f, w - 1.0f, h - 1.0f));
}

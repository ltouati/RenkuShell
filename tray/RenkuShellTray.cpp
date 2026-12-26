/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS Deskbar tray replicant add-on (`RenkuShellTray`).
 * Renders authentic BeOS/Haiku 3D HVIF vector icons for Control Center
 * (isometric brushed-metal slider deck) and Notification Center (glossy golden
 * bell with live ruby-red unread badge / DND indicator) via BIconUtils.
 * Subscribes to notification_server (`kNotificationStateChanged`) for 0.0%
 * polling and 0.0% idle CPU.
 */

#include <Bitmap.h>
#include <Deskbar.h>
#include <Entry.h>
#include <IconUtils.h>
#include <InterfaceDefs.h>
#include <MenuItem.h>
#include <Message.h>
#include <Messenger.h>
#include <PopUpMenu.h>
#include <Roster.h>
#include <View.h>
#include <Window.h>

#include <math.h>
#include <new>
#include <stdlib.h>
#include <string.h>

#include "RenkuShellIcons.h"

static const char* kTrayViewName = "RenkuShellTray";
static const char* kTrayAddonSignature = "application/x-vnd.RenkuOS-ShellTray";
static const char* kNotificationServerSig = "application/x-vnd.Haiku-notification_server";

static const uint32 kNotifSubscribe = 'nsub';
static const uint32 kNotifUnsubscribe = 'nuns';
static const uint32 kNotifStateChanged = 'nsch';
static const uint32 kNotifSetDnd = 'nsdn';

static const uint32 kMsgOpenControlCenter = 'rscc';
static const uint32 kMsgOpenNotificationCenter = 'rsnc';
static const uint32 kMsgToggleDnd = 'rsdn';
static const uint32 kMsgRemoveFromDeskbar = 'rsrm';


class _EXPORT RenkuShellTrayView : public BView {
public:
	RenkuShellTrayView(BRect frame)
		:
		BView(frame, kTrayViewName, B_FOLLOW_LEFT | B_FOLLOW_TOP,
			B_WILL_DRAW | B_SUBPIXEL_PRECISE | B_TRANSPARENT_BACKGROUND),
		fUnreadCount(0),
		fDnd(false),
		fHoverHalf(0),
		fIconSize(0),
		fControlIcon(NULL),
		fNotifIcon(NULL)
	{
	}

	RenkuShellTrayView(BMessage* archive)
		:
		BView(archive),
		fUnreadCount(0),
		fDnd(false),
		fHoverHalf(0),
		fIconSize(0),
		fControlIcon(NULL),
		fNotifIcon(NULL)
	{
	}

	virtual ~RenkuShellTrayView()
	{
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
	}

	virtual void DetachedFromWindow()
	{
		_SubscribeNotifications(false);
		BView::DetachedFromWindow();
	}

	virtual void MessageReceived(BMessage* message)
	{
		switch (message->what) {
			case kNotifStateChanged:
			{
				bool dnd = false;
				int32 unread = 0;
				if (message->FindBool("dnd", &dnd) == B_OK)
					fDnd = dnd;
				if (message->FindInt32("unread_count", &unread) == B_OK)
					fUnreadCount = unread > 0 ? unread : 0;
				Invalidate();
				break;
			}
			case B_COLORS_UPDATED:
				SetViewColor(B_TRANSPARENT_COLOR);
				Invalidate();
				BView::MessageReceived(message);
				break;
			case kMsgOpenControlCenter:
				_Launch("/boot/system/apps/RenkuControlCenter");
				break;
			case kMsgOpenNotificationCenter:
				_Launch("/boot/system/apps/RenkuNotificationCenter");
				break;
			case kMsgToggleDnd:
			{
				BMessenger server(kNotificationServerSig);
				if (server.IsValid()) {
					BMessage req(kNotifSetDnd);
					req.AddBool("dnd", !fDnd);
					server.SendMessage(&req);
				}
				break;
			}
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
			_Launch("/boot/system/apps/RenkuControlCenter");
		else
			_Launch("/boot/system/apps/RenkuNotificationCenter");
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
			// Glossy BeOS ruby-red badge dot with dark outline & specular spot
			float rad = s * 0.19f;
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

	void _SubscribeNotifications(bool subscribe)
	{
		BMessenger server(kNotificationServerSig);
		if (!server.IsValid())
			return;

		BMessage req(subscribe ? kNotifSubscribe : kNotifUnsubscribe);
		req.AddMessenger("target", BMessenger(this));
		if (subscribe) {
			BMessage reply;
			if (server.SendMessage(&req, &reply, 200000, 200000) == B_OK) {
				bool dnd = false;
				int32 unread = 0;
				if (reply.FindBool("dnd", &dnd) == B_OK)
					fDnd = dnd;
				if (reply.FindInt32("unread_count", &unread) == B_OK)
					fUnreadCount = unread > 0 ? unread : 0;
			}
		} else {
			server.SendMessage(&req);
		}
	}

	void _Launch(const char* path)
	{
		entry_ref ref;
		if (get_ref_for_path(path, &ref) == B_OK && be_roster != NULL)
			be_roster->Launch(&ref);
	}

	void _ShowContextMenu(BPoint screenWhere)
	{
		BPopUpMenu* menu = new(std::nothrow) BPopUpMenu("RenkuShellTrayMenu", false, false);
		if (menu == NULL)
			return;
		menu->SetAsyncAutoDestruct(true);
		menu->AddItem(new BMenuItem("Control Center",
			new BMessage(kMsgOpenControlCenter)));
		menu->AddItem(new BMenuItem("Notification Center",
			new BMessage(kMsgOpenNotificationCenter)));
		menu->AddSeparatorItem();
		BMenuItem* dndItem = new BMenuItem("Do Not Disturb",
			new BMessage(kMsgToggleDnd));
		dndItem->SetMarked(fDnd);
		menu->AddItem(dndItem);
		menu->AddSeparatorItem();
		menu->AddItem(new BMenuItem("Remove from Deskbar",
			new BMessage(kMsgRemoveFromDeskbar)));
		menu->SetTargetForItems(this);
		menu->Go(screenWhere, true, true, true);
	}

	int32		fUnreadCount;
	bool		fDnd;
	int			fHoverHalf;
	int32		fIconSize;
	BBitmap*	fControlIcon;
	BBitmap*	fNotifIcon;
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

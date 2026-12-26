/*
 * Copyright 2026, RenkuOS Contributors.
 * SPDX-License-Identifier: MIT
 *
 * Native RenkuOS Deskbar tray replicant add-on (`RenkuShellTray`).
 * Draws twin-slider (Control Center) and bell (Notification Center + live
 * unread badge / DND indicator) icons side-by-side inside Deskbar's tray.
 * Subscribes to notification_server (`kNotificationStateChanged`) for 0.0%
 * polling and 0.0% idle CPU.
 */

#include <Deskbar.h>
#include <Entry.h>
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
		fHoverHalf(0)
	{
	}

	RenkuShellTrayView(BMessage* archive)
		:
		BView(archive),
		fUnreadCount(0),
		fDnd(false),
		fHoverHalf(0)
	{
	}

	virtual ~RenkuShellTrayView()
	{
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
		rgb_color fg = ui_color(B_PANEL_TEXT_COLOR);
		rgb_color accent = ui_color(B_CONTROL_HIGHLIGHT_COLOR);

		float halfW = floorf(b.Width() * 0.5f);
		BRect leftRect(b.left, b.top, b.left + halfW - 1.0f, b.bottom);
		BRect rightRect(b.left + halfW + 1.0f, b.top, b.right, b.bottom);

		PushState();
		SetDrawingMode(B_OP_ALPHA);

		// Subtle translucent hover chip over Deskbar's native gradient
		if (fHoverHalf == 1 || fHoverHalf == 2) {
			BRect hr = (fHoverHalf == 1) ? leftRect : rightRect;
			rgb_color hoverFill = bg.IsDark()
				? make_color(255, 255, 255, 36)
				: make_color(0, 0, 0, 24);
			SetHighColor(hoverFill);
			FillRoundRect(hr.InsetByCopy(0.5f, 0.5f), 2.5f, 2.5f);
		}

		// Left glyph: Control Center twin sliders
		_DrawControlSliders(leftRect, fHoverHalf == 1 ? accent : fg);

		// Right glyph: Notification Center bell (+ unread dot / DND slash)
		_DrawBellGlyph(rightRect, fHoverHalf == 2 ? accent : fg, accent);

		PopState();
	}

private:
	void _DrawControlSliders(BRect r, rgb_color color)
	{
		float cx = (r.left + r.right) * 0.5f;
		float cy = (r.top + r.bottom) * 0.5f;
		float s = r.Width() < r.Height() ? r.Width() : r.Height();
		if (s < 14.0f)
			s = 14.0f;

		float w = s * 0.68f;
		float x0 = cx - w * 0.5f;
		float x1 = cx + w * 0.5f;
		float dy = s * 0.19f;
		float yTop = cy - dy;
		float yBot = cy + dy;

		SetHighColor(color);
		SetPenSize(s >= 20.0f ? 1.7f : 1.3f);
		SetLineMode(B_ROUND_CAP, B_ROUND_JOIN);
		StrokeLine(BPoint(x0, yTop), BPoint(x1, yTop));
		StrokeLine(BPoint(x0, yBot), BPoint(x1, yBot));

		float knobR = s * 0.135f;
		FillEllipse(BPoint(x0 + w * 0.28f, yTop), knobR, knobR);
		FillEllipse(BPoint(x0 + w * 0.72f, yBot), knobR, knobR);
	}

	void _DrawBellGlyph(BRect r, rgb_color color, rgb_color accent)
	{
		float cx = (r.left + r.right) * 0.5f;
		float cy = (r.top + r.bottom) * 0.5f;
		float s = r.Width() < r.Height() ? r.Width() : r.Height();
		if (s < 14.0f)
			s = 14.0f;

		SetHighColor(color);
		SetPenSize(s >= 20.0f ? 1.6f : 1.25f);
		SetLineMode(B_ROUND_CAP, B_ROUND_JOIN);

		// Bell dome + flared sides + brim + clapper scaled to tray height
		float domeW = s * 0.23f;
		float domeTop = cy - s * 0.28f;
		float domeMid = cy - s * 0.05f;
		float brimY = cy + s * 0.18f;
		BRect dome(cx - domeW, domeTop, cx + domeW, domeMid + domeW);
		StrokeArc(dome, 0.0f, 180.0f);
		StrokeLine(BPoint(cx - domeW, domeMid), BPoint(cx - s * 0.29f, brimY));
		StrokeLine(BPoint(cx + domeW, domeMid), BPoint(cx + s * 0.29f, brimY));
		StrokeLine(BPoint(cx - s * 0.33f, brimY), BPoint(cx + s * 0.33f, brimY));
		FillEllipse(BPoint(cx, cy + s * 0.29f), s * 0.085f, s * 0.085f);

		if (fDnd) {
			SetPenSize(s >= 20.0f ? 1.8f : 1.4f);
			StrokeLine(BPoint(cx - s * 0.33f, cy - s * 0.30f),
				BPoint(cx + s * 0.33f, cy + s * 0.30f));
		} else if (fUnreadCount > 0) {
			SetHighColor(accent);
			FillEllipse(BPoint(cx + s * 0.27f, cy - s * 0.24f),
				s * 0.15f, s * 0.15f);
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

	int32	fUnreadCount;
	bool	fDnd;
	int		fHoverHalf;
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
	float w = ceilf(h * 2.25f);
	if (maxWidth > 0.0f && w > maxWidth)
		w = maxWidth;
	return new(std::nothrow) RenkuShellTrayView(
		BRect(0.0f, 0.0f, w - 1.0f, h - 1.0f));
}

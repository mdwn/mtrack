// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
import 'package:fixnum/fixnum.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mtrack_remote/gen/player/v1/player.pb.dart' as pp;
import 'package:mtrack_remote/src/app/arrivals.dart';
import 'package:mtrack_remote/src/ui/settings_sheet.dart';
import 'package:mtrack_remote/src/ui/show_strip.dart';
import 'package:mtrack_remote/src/ui/widgets.dart';

import '../support/app_harness.dart';
import '../support/delivery.dart';
import '../support/rig.dart';

// Every sentence and button of the spec's Words a phone sees, said as the
// rig says them (`test/support/delivery.dart` writes them as the player's
// `deliver::words` does), over Bluetooth, where the app asks for them.

const String plays14 = 'This rig plays v14.';
const String arrivedLine =
    'v15 has arrived. From the hub · sent Tue 17:20 by Alex · changes Hold '
    'On and Neon.';
const String rule = 'Nothing on this rig changes until someone takes it.';
const String playingLine = 'Hold On is playing. A take waits until it ends.';
const String waitingLine =
    'This rig takes v15 when Hold On ends. It keeps playing v14 until then.';
const String takenLine = 'This rig plays v15. Taken at $takenAt, from a phone.';

/// Songs whose first is the one v15 changes.
List<RigSong> showSongs() => [
  RigSong('Hold On', lengthSeconds: 200),
  RigSong('Neon', lengthSeconds: 180),
];

void arrived(Rig rig) {
  rig
    ..songs = showSongs()
    ..playlists[rig.playlist] = rig.songs
    ..delivery = (RigDelivery()..arrived = true);
}

Finder button(String label) => find.byWidgetPredicate(
  (w) => w is ChunkyButton && w.semanticLabel == label,
);

/// [text] in the show sheet.
Finder inSheet(String text) =>
    find.descendant(of: find.byType(BottomSheet), matching: find.text(text));

/// [text] on the strip.
Finder onStrip(String text) =>
    find.descendant(of: find.byType(ShowStrip), matching: find.text(text));

/// The strip's card, when it shows one.
final Finder strip = find.descendant(
  of: find.byType(ShowStrip),
  matching: find.byType(RowCard),
);

/// The buttons of the sheet.
final Finder sheetButtons = find.descendant(
  of: find.byType(BottomSheet),
  matching: find.byType(ChunkyButton),
);

/// The texts of the sheet, in order.
List<String> sheetTexts(WidgetTester tester) => [
  for (final text in tester.widgetList<Text>(
    find.descendant(of: find.byType(BottomSheet), matching: find.byType(Text)),
  ))
    ?text.data,
];

Future<void> openShow(AppHarness h) async {
  await h.tester.tap(find.byType(ShowStrip));
  await h.settle();
  await h.tester.pump(const Duration(milliseconds: 500));
}

Future<void> press(AppHarness h, String label) async {
  await h.tester.ensureVisible(button(label));
  await h.tester.tap(button(label));
  await h.settle();
  await h.tester.pump(const Duration(milliseconds: 500));
}

Future<void> openSettings(AppHarness h) async {
  appVersion = () async => '0.1.0 (1)';
  await h.tester.tap(find.byTooltip('Settings'));
  await h.settle();
  await h.tester.pump(const Duration(milliseconds: 400));
}

/// Lets the app ask again, as it does every few seconds over Bluetooth.
Future<void> askAgain(AppHarness h) => h.advance(deliveryAskInterval);

void main() {
  group('the strip', () {
    appTest(
      'says what the rig plays when nothing has arrived, with no button',
      (h) async {
        expect(onStrip(plays14), findsOneWidget);
        await openShow(h);
        expect(sheetTexts(h.tester), ['Show', plays14]);
        expect(sheetButtons, findsNothing);
      },
      setup: (rig) => rig.delivery = RigDelivery(),
    );

    appTest('is not there for a player from before deliveries', (h) async {
      expect(strip, findsNothing);
      expect(find.textContaining('This rig'), findsNothing);
      await askAgain(h);
      await askAgain(h);
      // It said once that it never will, and is not asked again.
      expect(
        h.rig.player.received.where((r) => r.method == 'GetDelivery'),
        hasLength(1),
      );
      // The settings say why.
      await openSettings(h);
      expect(
        find.text(
          'This player runs an older mtrack, so the show strip is not '
          'shown. Update mtrack on the player to use it.',
        ),
        findsOneWidget,
      );
    }, setup: (rig) => rig.deliveriesTooOld = true);

    appTest('is not there for a rig with no project, nor named in settings', (
      h,
    ) async {
      expect(strip, findsNothing);
      await askAgain(h);
      expect(
        h.rig.player.received.where((r) => r.method == 'GetDelivery'),
        hasLength(2),
      );
      await openSettings(h);
      expect(find.textContaining('older mtrack'), findsNothing);
    });

    appTest('is not there for a rig that has taken nothing and has nothing', (
      h,
    ) async {
      expect(find.textContaining('This rig'), findsNothing);
      expect(strip, findsNothing);
    }, setup: (rig) => rig.delivery = (RigDelivery()..plays = null));

    appTest(
      'says a version is arriving, and that nothing changes',
      (h) async {
        const line =
            'v15 is arriving from the hub: 130 of 240 MB. Nothing on this '
            'rig changes until someone takes it.';
        expect(onStrip(line), findsOneWidget);
        await openShow(h);
        expect(sheetTexts(h.tester), ['Show', plays14, line]);
        expect(sheetButtons, findsNothing);
      },
      setup: (rig) => rig.delivery = (RigDelivery()
        ..arrived = true
        ..whole = false
        ..have = 130000000),
    );

    appTest(
      'says an arrival stopped, that nothing that plays changed, and how '
      'it carries on',
      (h) async {
        const line =
            'v15 stopped arriving at 130 of 240 MB: the connection dropped '
            'at 17:52. Nothing that plays was changed: this rig still plays '
            'v14. The 130 MB fetched are kept, to carry on. Run the same '
            'pull to carry on.';
        expect(onStrip(line), findsOneWidget);
      },
      setup: (rig) => rig.delivery = (RigDelivery()
        ..arrived = true
        ..whole = false
        ..have = 130000000
        ..stoppedCause = 'the connection dropped at 17:52'),
    );

    appTest(
      'follows the rig while the app is open',
      (h) async {
        expect(onStrip(plays14), findsOneWidget);
        h.rig.delivery!.arrived = true;
        await askAgain(h);
        expect(onStrip(arrivedLine), findsOneWidget);
      },
      setup: (rig) {
        arrived(rig);
        rig.delivery!.arrived = false;
      },
    );
  });

  group('an arrival', () {
    appTest('is offered with Take and Not now, and the rule', (h) async {
      expect(onStrip(arrivedLine), findsOneWidget);
      await openShow(h);
      expect(sheetTexts(h.tester), [
        'Show',
        plays14,
        arrivedLine,
        'Take v15',
        'Not now',
        rule,
      ]);
    }, setup: arrived);

    appTest('is taken at once when nothing plays, then can be undone', (
      h,
    ) async {
      await openShow(h);
      await press(h, 'Take v15');
      expect(h.rig.delivery!.plays, 15);
      expect(inSheet(takenLine), findsOneWidget);
      expect(button('Undo the take (back to v14)'), findsOneWidget);
      expect(button('Take v15'), findsNothing);
      expect(onStrip(takenLine), findsOneWidget);

      await press(h, 'Undo the take (back to v14)');
      expect(h.rig.delivery!.plays, 14);
      expect(sheetTexts(h.tester), ['Show', plays14]);
    }, setup: arrived);

    appTest(
      'says a song is playing before Take, waits for it, and is taken when '
      'it ends',
      (h) async {
        h.rig.playing = true;
        h.rig.publish();
        await askAgain(h);
        await openShow(h);
        // Said before any press, with the buttons under it.
        expect(sheetTexts(h.tester), [
          'Show',
          plays14,
          arrivedLine,
          playingLine,
          'Take v15',
          'Not now',
          rule,
        ]);

        await press(h, 'Take v15');
        expect(h.rig.delivery!.waits, isTrue);
        expect(sheetTexts(h.tester), ['Show', plays14, waitingLine, 'Cancel']);
        expect(onStrip(waitingLine), findsOneWidget);

        // The song ends: the rig takes it, and the app hears of it at once.
        h.rig.playing = false;
        h.rig.publish();
        await h.settle();
        expect(h.rig.delivery!.plays, 15);
        expect(inSheet(takenLine), findsOneWidget);
        expect(button('Cancel'), findsNothing);
        expect(button('Undo the take (back to v14)'), findsOneWidget);
      },
      setup: arrived,
    );

    appTest('a waiting take is called off by Cancel', (h) async {
      h.rig.playing = true;
      h.rig.publish();
      await askAgain(h);
      await openShow(h);
      await press(h, 'Take v15');
      await press(h, 'Cancel');
      expect(h.rig.delivery!.waits, isFalse);
      expect(inSheet('Cancelled. This rig stays on v14.'), findsOneWidget);
      expect(button('Cancel'), findsNothing);
      expect(button('Take v15'), findsOneWidget);
      // The song ends, and nothing is taken.
      h.rig.playing = false;
      h.rig.publish();
      await askAgain(h);
      expect(h.rig.delivery!.plays, 14);
    }, setup: arrived);

    appTest('is put away by Not now, which the rig is told', (h) async {
      await openShow(h);
      await press(h, 'Not now');
      expect(find.byType(BottomSheet), findsNothing);
      expect(onStrip(plays14), findsOneWidget);
      final asked = h.rig.player.received.where((r) => r.method == 'NotNow');
      expect(asked, hasLength(1));
      expect(
        pp.NotNowRequest.fromBuffer(asked.single.payload).version,
        Int64(15),
      );
      expect(h.rig.delivery!.notNow, 15);
      expect(
        h.rig.player.received.map((r) => r.method),
        isNot(anyOf(contains('Take'), contains('CancelTake'))),
      );
      // The rig still offers v15; the phone keeps it put away.
      await askAgain(h);
      expect(onStrip(plays14), findsOneWidget);
      await openShow(h);
      expect(sheetTexts(h.tester), ['Show', plays14]);
    }, setup: arrived);

    appTest("says the rig's refusal of Not now, and stays open", (h) async {
      await openShow(h);
      // Another version arrived after the sheet was shown.
      h.rig.delivery!.next = 16;
      await press(h, 'Not now');
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(
        inSheet('v15 is not what has arrived, so Not now changes nothing.'),
        findsOneWidget,
      );
      expect(h.rig.delivery!.notNow, isNull);
    }, setup: arrived);

    appTest(
      'calls off a take that waits, by Not now from a sheet shown before it',
      (h) async {
        h.rig.playing = true;
        h.rig.publish();
        await h.settle();
        await openShow(h);
        expect(button('Not now'), findsOneWidget);
        // Another surface takes v15 while the song plays.
        h.rig.delivery!.waits = true;
        await press(h, 'Not now');
        expect(find.byType(BottomSheet), findsNothing);
        expect(h.rig.delivery!.waits, isFalse);
        expect(onStrip(plays14), findsOneWidget);
        // The song ends, and nothing is taken.
        h.rig.playing = false;
        h.rig.publish();
        await askAgain(h);
        expect(h.rig.delivery!.plays, 14);
        expect(onStrip(plays14), findsOneWidget);
      },
      setup: arrived,
    );
  });

  group('a song changed on the rig', () {
    const playsChanged =
        "This rig plays v14, with Hold On as changed here from Moose's Pixel "
        'at 16:40.';
    const both =
        "Hold On was changed here at 16:40, from Moose's Pixel. v15 changes "
        "Hold On too. Taking v15 keeps the rig's Hold On; v15's Hold On is "
        'set aside on the rig, and you can switch to it later.';
    const takenKept =
        "This rig plays v15, with Hold On as changed here from Moose's Pixel "
        'at 16:40. Taken at $takenAt, from a phone.';

    void changed(Rig rig) {
      arrived(rig);
      rig.delivery!.holdOnChanged = true;
    }

    appTest(
      'is kept by the take, and the arrival\'s copy can be switched to and '
      'back',
      (h) async {
        await openShow(h);
        expect(sheetTexts(h.tester), [
          'Show',
          playsChanged,
          arrivedLine,
          both,
          "Take v15, keep the rig's Hold On",
          'Not now',
          rule,
        ]);
        // There is no button that takes the arrival's copy.
        expect(button('Take v15'), findsNothing);

        await press(h, "Take v15, keep the rig's Hold On");
        // The set-aside path is the rig's surfaces', not the phone's.
        expect(sheetTexts(h.tester), [
          'Show',
          takenKept,
          'Undo the take (back to v14)',
          "Set aside: v15's Hold On.",
          "Use v15's Hold On instead",
        ]);

        await press(h, "Use v15's Hold On instead");
        expect(h.rig.delivery!.setAside, 'rig');
        expect(
          inSheet("Hold On is now v15's. The rig's Hold On is set aside."),
          findsOneWidget,
        );
        expect(button("Use the rig's Hold On again"), findsOneWidget);
        // The take's undo is a separate act, and still there.
        expect(button('Undo the take (back to v14)'), findsOneWidget);

        await press(h, "Use the rig's Hold On again");
        expect(h.rig.delivery!.setAside, 'arrival');
        expect(inSheet("Set aside: v15's Hold On."), findsOneWidget);
      },
      setup: changed,
    );

    for (final look in Look.all) {
      appTest(
        'fits a small phone with every line and button, $look',
        (h) async {
          h.rig.playing = true;
          h.rig.publish();
          await askAgain(h);
          expect(find.byType(ShowStrip), findsOneWidget);
          await openShow(h);
          expect(inSheet(playingLine), findsOneWidget);
          await h.tester.ensureVisible(button('Not now'));
          await h.tester.pump();
          expect(h.tester.takeException(), isNull);
        },
        setup: changed,
        look: look,
      );
    }
  });

  group('a take that cannot be made', () {
    const refused =
        "v15 can't be taken: songs/Neon/song.yaml does not load. This rig "
        'still plays v14.';

    appTest('says why, and what still plays', (h) async {
      expect(onStrip(refused), findsOneWidget);
      await openShow(h);
      expect(sheetTexts(h.tester), ['Show', plays14, refused]);
    }, setup: (rig) => rig.delivery = (RigDelivery()..refused = refused));

    appTest('says there is nothing to take when nothing has arrived whole', (
      h,
    ) async {
      await openShow(h);
      // It went from the rig after the app last asked.
      h.rig.delivery!.arrived = false;
      await press(h, 'Take v15');
      expect(
        inSheet('Nothing has arrived whole, so there is nothing to take.'),
        findsOneWidget,
      );
    }, setup: arrived);

    appTest('says the player is locked', (h) async {
      await openShow(h);
      h.rig.locked = true;
      await press(h, 'Take v15');
      expect(
        inSheet('Player is locked. Unlock to make changes.'),
        findsOneWidget,
      );
      expect(h.rig.delivery!.plays, 14);
    }, setup: arrived);
  });
}

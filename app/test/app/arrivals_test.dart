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
import 'package:fake_async/fake_async.dart';
import 'package:fixnum/fixnum.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mtrack_remote/gen/player/v1/player.pb.dart' as pp;
import 'package:mtrack_remote/src/app/arrivals.dart';
import 'package:mtrack_remote/src/app/ports.dart';
import 'package:mtrack_remote/src/app/session.dart';

import '../support/delivery.dart';
import '../support/fake_player.dart';
import '../support/session_harness.dart';

const String ip = '192.168.1.40';

/// A player reached over Wi-Fi alone.
const RememberedPlayer overWifi = RememberedPlayer(
  id: 'wifi:$ip:43234',
  name: 'stage',
  hosts: [ip],
  port: 43234,
  bluetooth: false,
);

const String plays14 = 'This rig plays v14.';

void main() {
  /// Runs [body] in fake time over a rig with deliveries ([wifi]: reached
  /// over Wi-Fi), and checks nothing is left running once it is over.
  void scenario(
    String name,
    void Function(Harness h) body, {
    bool wifi = false,
    RigDelivery? delivery,
  }) {
    test(name, () {
      fakeAsync((async) {
        final h = Harness(
          async,
          withWifi: wifi,
          player: wifi ? overWifi : null,
        );
        h.rig.delivery = delivery ?? RigDelivery();
        h.rig.publish();
        if (wifi) {
          h.wifi!.reachable.add(ip);
        }
        body(h);
        h.session.dispose();
        h.settle();
        expect(async.pendingTimers, isEmpty);
      });
    });
  }

  Arrivals of(Harness h) => h.session.arrivals;

  List<String> texts(Harness h) => [for (final line in of(h).lines) line.text];

  void press(Harness h, String kind) {
    of(h).press(pp.DeliveryAction(kind: kind));
    h.settle();
  }

  group('over Bluetooth', () {
    scenario('asks on connecting, then every few seconds', (h) {
      h.connect();
      expect(h.count('GetDelivery'), 1);
      expect(texts(h), [plays14]);
      h.elapse(deliveryAskInterval);
      expect(h.count('GetDelivery'), 2);
      h.rig.delivery!.arrived = true;
      h.elapse(deliveryAskInterval);
      expect(of(h).stripLine, startsWith('v15 has arrived.'));
    });

    scenario('asks nothing in the background, and asks on coming back', (h) {
      h.connect();
      h.session.setForeground(false);
      h.elapse(deliveryAskInterval * 4);
      expect(h.count('GetDelivery'), 1);
      h.session.setForeground(true);
      h.settle();
      expect(h.count('GetDelivery'), 2);
    });

    scenario('asks at once when a song starts or stops', (h) {
      h.connect();
      h.rig.playing = true;
      h.rig.publish();
      h.settle();
      expect(h.count('GetDelivery'), 2);
      h.rig.playing = false;
      h.rig.publish();
      h.settle();
      expect(h.count('GetDelivery'), 3);
    });

    scenario('stops asking a player that does not know the call', (h) {
      h.player.handlers['GetDelivery'] = (_) =>
          FakeReply.error(12, 'unknown method GetDelivery');
      h.connect();
      h.elapse(deliveryAskInterval * 3);
      expect(h.count('GetDelivery'), 1);
      expect(of(h).delivery, isNull);
      expect(of(h).stripLine, isNull);
    });

    scenario('shows nothing for a player with no project, and asks again', (h) {
      h.player.handlers['GetDelivery'] = (_) => FakeReply.error(
        9,
        'This player runs without a project directory, so it takes nothing.',
      );
      h.connect();
      expect(of(h).stripLine, isNull);
      h.elapse(deliveryAskInterval);
      expect(h.count('GetDelivery'), 2);
    });

    scenario('keeps what it had when the answer is not a delivery', (h) {
      h.connect();
      // A field's tag with its value cut off.
      h.player.handlers['GetDelivery'] = (_) => FakeReply.raw(const [0x08]);
      h.elapse(deliveryAskInterval);
      expect(texts(h), [plays14]);
    });

    scenario('asks a player that could not say again once it reconnects', (h) {
      h.player.handlers['GetDelivery'] = (_) =>
          FakeReply.error(7, 'method GetDelivery is not allowed');
      h.connect();
      h.elapse(deliveryAskInterval);
      expect(h.count('GetDelivery'), 1);
      // Updated while the link was down.
      h.player.handlers['GetDelivery'] = (_) =>
          FakeReply.ok(h.rig.delivery!.toProto());
      h.player.disconnect();
      h.elapse(const Duration(seconds: 10));
      expect(h.session.phase, ConnectionPhase.ready);
      expect(h.count('GetDelivery'), greaterThan(1));
      expect(texts(h), [plays14]);
    });

    scenario('keeps what it had while the rig is busy with a command', (h) {
      h.connect();
      h.player.handlers['GetDelivery'] = (_) => FakeReply.error(
        14,
        'Another mtrack command is working on this '
        'project.',
      );
      h.elapse(deliveryAskInterval);
      expect(texts(h), [plays14]);
    });

    scenario('forgets the rig of a player that is forgotten', (h) {
      h.connect();
      expect(of(h).delivery, isNotNull);
      h.session.forget();
      h.settle();
      expect(of(h).delivery, isNull);
      expect(of(h).lines, isEmpty);
    });
  });

  group('over Wi-Fi', () {
    scenario('asks once on connecting, then reads the status', (h) {
      h.connect();
      expect(texts(h), [plays14]);
      expect(h.count('GetDelivery'), 1);
      h.rig.delivery!.arrived = true;
      h.rig.publish();
      h.settle();
      expect(of(h).stripLine, startsWith('v15 has arrived.'));
      h.elapse(deliveryAskInterval * 3);
      expect(h.count('GetDelivery'), 1);
    }, wifi: true);

    scenario(
      'keeps what it has through statuses sent before the player read it',
      (h) {
        h.connect();
        expect(texts(h), [plays14]);
        // A new stream's first statuses: the player has not read the
        // delivery for it yet.
        for (final watcher in List.of(h.rig.watchers)) {
          watcher(h.rig.status..clearDelivery());
        }
        h.settle();
        expect(texts(h), [plays14]);
      },
      wifi: true,
    );

    scenario('shows nothing for a player whose status has no delivery', (h) {
      h.rig.delivery = null;
      h.connect();
      expect(of(h).delivery, isNull);
      expect(of(h).stripLine, isNull);
    }, wifi: true);

    scenario(
      'passes over a status still saying what was there before a take',
      (h) {
        h.connect();
        final before = h.rig.status;
        press(h, 'take');
        expect(texts(h).first, startsWith('This rig plays v15.'));
        // The player's status read the delivery before the take.
        for (final watcher in List.of(h.rig.watchers)) {
          watcher(before);
        }
        h.settle();
        expect(texts(h).first, startsWith('This rig plays v15.'));
        // A status that moved on is taken at once.
        h.rig.publish();
        h.settle();
        expect(texts(h).first, startsWith('This rig plays v15.'));
        // Long after, the old delivery is what the rig says (an undo made
        // elsewhere), and is taken.
        h.elapse(deliveryStaleWindow);
        for (final watcher in List.of(h.rig.watchers)) {
          watcher(before);
        }
        h.settle();
        expect(texts(h).first, plays14);
      },
      wifi: true,
      delivery: RigDelivery()..arrived = true,
    );
  });

  group('the buttons', () {
    scenario('Not now puts the arrival away until another version arrives', (
      h,
    ) {
      h.connect();
      press(h, 'not_now');
      expect(texts(h), [plays14]);
      expect(h.count('Take'), 0);
      h.elapse(deliveryAskInterval);
      expect(texts(h), [plays14]);
      h.rig.delivery!.next = 16;
      h.elapse(deliveryAskInterval);
      expect(of(h).stripLine, startsWith('v16 has arrived.'));
    }, delivery: RigDelivery()..arrived = true);

    scenario('Not now tells the rig, for the version that has arrived', (h) {
      h.connect();
      press(h, 'not_now');
      expect(h.count('NotNow'), 1);
      expect(h.rig.delivery!.notNow, 15);
      expect(of(h).said, isNull);
      expect(of(h).busy, isFalse);
    }, delivery: RigDelivery()..arrived = true);

    scenario("Not now says the rig's refusal, and still puts it away", (h) {
      h.connect();
      h.rig.delivery!.next = 16;
      press(h, 'not_now');
      expect(
        of(h).said,
        'v15 is not what has arrived, so Not now changes nothing.',
      );
      // What the rig says now has v16, which is not put away.
      h.elapse(deliveryAskInterval);
      expect(of(h).stripLine, startsWith('v16 has arrived.'));
    }, delivery: RigDelivery()..arrived = true);

    scenario('Not now while the player is locked says so', (h) {
      h.connect();
      h.rig.locked = true;
      press(h, 'not_now');
      expect(of(h).said, 'Player is locked. Unlock to make changes.');
      expect(texts(h), [plays14]);
    }, delivery: RigDelivery()..arrived = true);

    scenario('Not now to a player from before it puts it away, quietly', (h) {
      h.player.handlers['NotNow'] = (_) =>
          FakeReply.error(7, 'method is not allowed');
      h.connect();
      press(h, 'not_now');
      expect(h.count('NotNow'), 1);
      expect(of(h).said, isNull);
      expect(texts(h), [plays14]);
    }, delivery: RigDelivery()..arrived = true);

    scenario('Not now with no link puts it away, and tells nobody', (h) {
      h.connect();
      h.player.disconnect();
      h.settle();
      press(h, 'not_now');
      expect(h.count('NotNow'), 0);
      expect(texts(h), [plays14]);
    }, delivery: RigDelivery()..arrived = true);

    scenario('Not now calls off a take of that version that waits', (h) {
      h.rig.playing = true;
      h.rig.publish();
      h.connect();
      expect(of(h).stripLine, startsWith('v15 has arrived.'));
      // Taken elsewhere while the song plays; the phone has not asked since.
      h.rig.delivery!.waits = true;
      press(h, 'not_now');
      expect(h.rig.delivery!.waits, isFalse);
      expect(of(h).stripLine, plays14);
      h.rig.playing = false;
      h.rig.publish();
      h.settle();
      expect(h.rig.delivery!.plays, 14);
      expect(of(h).stripLine, plays14);
    }, delivery: RigDelivery()..arrived = true);

    scenario(
      'Not now over Wi-Fi tells the rig too',
      (h) {
        h.connect();
        press(h, 'not_now');
        expect(h.count('NotNow'), 1);
        expect(texts(h), [plays14]);
        // The rig's statuses still offer v15, which stays put away.
        h.rig.publish();
        h.settle();
        expect(texts(h), [plays14]);
      },
      wifi: true,
      delivery: RigDelivery()..arrived = true,
    );

    scenario('Not now never puts away a take that waits', (h) {
      h.rig.playing = true;
      h.connect();
      press(h, 'take');
      press(h, 'not_now');
      expect(of(h).stripLine, startsWith('This rig takes v15 when'));
    }, delivery: RigDelivery()..arrived = true);

    scenario("say the rig's answer once, and only when no line says it", (h) {
      h.rig.playing = true;
      h.rig.publish();
      h.connect();
      press(h, 'take');
      // The answer is the waiting line itself.
      expect(of(h).said, isNull);
      press(h, 'cancel');
      expect(of(h).said, 'Cancelled. This rig stays on v14.');
      of(h).forgetSaid();
      expect(of(h).said, isNull);
    }, delivery: RigDelivery()..arrived = true);

    scenario('send one request at a time', (h) {
      h.player.handlers['Take'] = (_) => FakeReply.ok(
        pp.TakeResponse(version: Int64(15)),
        delay: const Duration(seconds: 1),
      );
      h.connect();
      of(h).press(pp.DeliveryAction(kind: 'take'));
      of(h).press(pp.DeliveryAction(kind: 'take'));
      h.settle();
      expect(of(h).busy, isTrue);
      h.elapse(const Duration(seconds: 1));
      expect(h.count('Take'), 1);
      expect(of(h).busy, isFalse);
    }, delivery: RigDelivery()..arrived = true);

    scenario('wait for no answer that went with a link that dropped', (h) {
      h.player.handlers['Take'] = (_) => FakeReply.ok(
        pp.TakeResponse(version: Int64(15)),
        delay: const Duration(seconds: 1),
      );
      h.connect();
      of(h).press(pp.DeliveryAction(kind: 'take'));
      h.settle();
      expect(of(h).busy, isTrue);
      h.player.disconnect();
      h.elapse(const Duration(seconds: 10));
      expect(h.session.phase, ConnectionPhase.ready);
      expect(of(h).busy, isFalse);
    }, delivery: RigDelivery()..arrived = true);

    scenario('do nothing for a button this app does not know', (h) {
      h.connect();
      final before = h.player.received.length;
      press(h, 'something_new');
      expect(h.player.received.length, before + 1);
      expect(h.player.received.last.method, 'GetDelivery');
      expect(of(h).said, isNull);
    });
  });

  test('the set-aside path is left out on a phone, and nothing else is', () {
    expect(
      phoneText(
        pp.DeliveryLine(
          part: 'set_aside',
          text:
              "Set aside: v15's Hold On, in "
              '`.mtrack/arrivals/set-aside/v15/songs/Hold On/`.',
        ),
      ),
      "Set aside: v15's Hold On.",
    );
    const swapped = "Hold On is now v15's. The rig's Hold On is set aside.";
    expect(
      phoneText(pp.DeliveryLine(part: 'set_aside', text: swapped)),
      swapped,
    );
    const other = 'This rig plays v14.';
    expect(phoneText(pp.DeliveryLine(part: 'plays', text: other)), other);
  });
}

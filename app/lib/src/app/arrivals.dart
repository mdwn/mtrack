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
import 'dart:async';

import 'package:fixnum/fixnum.dart';
import 'package:flutter/foundation.dart';

import '../../gen/player/v1/player.pb.dart' as player;
import '../protocol/player_channel.dart';
import '../protocol/player_client.dart';
import '../protocol/player_exception.dart';
import 'failure.dart';

/// How often the delivery is asked for where the status does not carry it:
/// over Bluetooth, whose status characteristic has no room for it.
const Duration deliveryAskInterval = Duration(seconds: 5);

/// How long after a button's answer a status still carrying the delivery
/// from before the press is passed over. The player reads the delivery it
/// puts in the status every 3 s, and sends a status every second while a
/// song plays, so for up to 3 s after a Take those can still say what had
/// arrived: the sheet would go back to offering Take.
const Duration deliveryStaleWindow = Duration(seconds: 4);

/// The Show strip's state: where the rig stands with its deliveries, as the
/// rig says it, and the buttons that act on it.
///
/// The sentences are the rig's own (`deliver::words` in the player), sent
/// with the delivery as `lines`, so every surface says the same; the app
/// shows them as they are but for the set-aside path, which the app leaves
/// out (see [phoneText]). Over Wi-Fi the delivery comes with the status,
/// and is asked for once on connecting, since the player's first statuses
/// on a new stream come before it has read it; over Bluetooth it is asked
/// for every [deliveryAskInterval], and at once when a song starts or
/// stops, since a take that waits is made then.
class Arrivals extends ChangeNotifier {
  /// Arrivals over the session's connection.
  Arrivals({
    required this._client,
    required this._isReady,
    required this._lostIfUnanswered,
    required this._monotonic,
    this.interval = deliveryAskInterval,
  });

  final PlayerClient? Function() _client;
  final bool Function() _isReady;
  final bool Function(PlayerClient client, Object error) _lostIfUnanswered;
  final Duration Function() _monotonic;

  /// How often the delivery is asked for over Bluetooth.
  final Duration interval;

  player.Delivery? _delivery;
  Int64? _notNow;
  String? _said;
  player.Delivery? _passOver;
  Duration _passOverUntil = Duration.zero;
  bool _busy = false;
  bool _ready = false;
  bool _foreground = true;
  bool _cannotSay = false;
  bool? _playing;
  bool _asking = false;
  Timer? _timer;
  bool _disposed = false;

  /// Where the rig stands, or null before it is known, and for a player
  /// that cannot say: one from before deliveries, or with no project.
  player.Delivery? get delivery => _delivery;

  /// The lines the strip's sheet shows, in the rig's order, with their
  /// buttons: all of them, but for the arrival's while Not now holds for
  /// the version that has arrived. A take that waits is never put away.
  List<player.DeliveryLine> get lines {
    final delivery = _delivery;
    if (delivery == null) {
      return const [];
    }
    final putAway =
        _notNow != null &&
        delivery.hasArrived() &&
        delivery.arrived.version == _notNow &&
        !delivery.waitsForSong;
    return [
      for (final line in delivery.lines)
        if (!(putAway && line.part == 'arrival'))
          line.text == phoneText(line)
              ? line
              : (line.deepCopy()..text = phoneText(line)),
    ];
  }

  /// The one line the strip says: what has arrived (or is arriving, waits,
  /// or can't be taken) first, else what the rig plays. Null when there is
  /// nothing to say.
  String? get stripLine {
    final shown = lines;
    if (shown.isEmpty) {
      return said;
    }
    return (shown.where((line) => line.part == 'arrival').firstOrNull ??
            shown.first)
        .text;
  }

  /// What the rig answered to the last button, or why it refused, until
  /// the next press or [forgetSaid]. Null when the answer is a line the rig
  /// showed with it (a Take's answer is the line that then shows), which
  /// would only say it twice, and later say what is no longer so.
  String? get said => _said;

  /// True when the connected player is from before deliveries: it refused
  /// `GetDelivery` as a method it does not have or allow. Forgotten on each
  /// connection, until it is asked again.
  bool get tooOld => _cannotSay;

  /// True while a button's request is out: the buttons wait for it.
  bool get busy => _busy;

  /// Takes a status as it arrives. Over Wi-Fi it carries the delivery once
  /// the player has read it (a status without one says nothing new: a
  /// player that has none is known from the first ask); over Bluetooth it
  /// never does, and a song starting or stopping is the moment a waiting
  /// take is made, so the delivery is asked for then.
  void onStatus(player.RemoteStatus status) {
    final client = _client();
    if (client == null) {
      return;
    }
    if (client.carrier == Carrier.wifi) {
      if (status.hasDelivery()) {
        _accept(status.delivery, fromStatus: true);
      }
      return;
    }
    final was = _playing;
    _playing = status.playing;
    if (was != null && was != status.playing) {
      unawaited(_ask());
    }
  }

  /// The link came up or went down. Up, the delivery is asked for at once,
  /// and over Bluetooth every [interval] while the app is on screen.
  void linkChanged({required bool ready}) {
    if (_ready == ready) {
      return;
    }
    _ready = ready;
    _schedule();
    if (ready) {
      // A player may have been updated while the link was down.
      if (_cannotSay) {
        _cannotSay = false;
        _notify();
      }
      unawaited(_ask(evenOverWifi: true));
    }
  }

  /// The app came to the foreground or left it. Nothing is asked for in
  /// the background; coming back asks at once.
  void setForeground(bool foreground) {
    if (_foreground == foreground) {
      return;
    }
    _foreground = foreground;
    _schedule();
    if (foreground) {
      unawaited(_ask());
    }
  }

  /// Forgets the last answer: the sheet it was said in has closed.
  void forgetSaid() {
    if (_said != null) {
      _said = null;
      _notify();
    }
  }

  /// Forgets everything of the player that was connected.
  void clear() {
    _delivery = null;
    _notNow = null;
    _said = null;
    _passOver = null;
    _cannotSay = false;
    _playing = null;
    _busy = false;
    _notify();
  }

  /// Does what [action] says: asks the rig to take, cancel, undo or swap,
  /// or says Not now, and shows what it answers.
  ///
  /// Not now puts the arrival away on the phone at once, whether or not the
  /// rig can be told: the rig's lines go on offering the arrival, since the
  /// rig's Not now changes nothing it plays. Told, the rig calls off a take
  /// of that version that waits, and tells a hub it is paired with that it
  /// stays where it is.
  Future<void> press(player.DeliveryAction action) async {
    final notNow = action.kind == 'not_now';
    if (notNow) {
      final delivery = _delivery;
      // A take that waits is offered Cancel, not Not now.
      if (delivery == null || !delivery.hasArrived() || delivery.waitsForSong) {
        return;
      }
      _notNow = delivery.arrived.version;
      _notify();
    }
    final client = _client();
    if (client == null || !_isReady() || _busy) {
      return;
    }
    _busy = true;
    _said = null;
    _notify();
    final before = _delivery;
    try {
      final (message, after) = await _send(client, action);
      if (_client() != client) {
        return;
      }
      final shown = after?.lines.any((line) => line.text == message) ?? false;
      // Not now's answer says what the rig plays, which its first line
      // already says.
      _said = message.isEmpty || shown || notNow ? null : message;
      if (after != null) {
        _passOver = before;
        _passOverUntil = _monotonic() + deliveryStaleWindow;
        _accept(after);
      }
    } on Object catch (e) {
      if (_client() != client) {
        return;
      }
      _lostIfUnanswered(client, e);
      // A player from before NotNow has no one to tell: the arrival is put
      // away all the same, and there is nothing to say.
      _said =
          notNow &&
              e is PlayerException &&
              (e.code == GrpcCode.unimplemented || e.isPermissionDenied)
          ? null
          : describeFailure(e);
    } finally {
      // Whichever link the answer came on: a request that went with a link
      // must not keep the buttons waiting on the next.
      _busy = false;
      _notify();
    }
    if (client.carrier != Carrier.wifi) {
      unawaited(_ask());
    }
  }

  Future<(String, player.Delivery?)> _send(
    PlayerClient client,
    player.DeliveryAction action,
  ) async {
    switch (action.kind) {
      case 'take':
        final reply = await client.take();
        return (reply.message, reply.hasDelivery() ? reply.delivery : null);
      case 'cancel':
        final reply = await client.cancelTake();
        return (reply.message, reply.hasDelivery() ? reply.delivery : null);
      case 'undo':
        final reply = await client.undo();
        return (reply.message, reply.hasDelivery() ? reply.delivery : null);
      case 'not_now':
        final reply = await client.notNow(_notNow!);
        return (reply.message, reply.hasDelivery() ? reply.delivery : null);
      case 'use_set_aside':
      case 'use_rigs':
        final reply = await client.useSetAside(
          action.unit,
          rigs: action.kind == 'use_rigs',
        );
        return (reply.message, reply.hasDelivery() ? reply.delivery : null);
    }
    // A button this app does not know, from a newer player: nothing to do.
    return ('', null);
  }

  /// Takes [delivery] as where the rig stands. One from a status that is
  /// still the one before a button's answer is passed over for
  /// [deliveryStaleWindow] (see there).
  void _accept(player.Delivery? delivery, {bool fromStatus = false}) {
    if (fromStatus &&
        _passOver != null &&
        _monotonic() < _passOverUntil &&
        delivery == _passOver) {
      return;
    }
    if (fromStatus && delivery != _passOver) {
      _passOver = null;
    }
    if (delivery == _delivery) {
      return;
    }
    _delivery = delivery;
    _notify();
  }

  void _schedule() {
    _timer?.cancel();
    _timer = null;
    if (_ready && _foreground && !_disposed) {
      _timer = Timer.periodic(interval, (_) => unawaited(_ask()));
    }
  }

  /// Asks the player where the rig stands, where the status does not say:
  /// over Bluetooth, and over Wi-Fi only when [evenOverWifi].
  Future<void> _ask({bool evenOverWifi = false}) async {
    final client = _client();
    if (client == null ||
        (client.carrier == Carrier.wifi && !evenOverWifi) ||
        !_ready ||
        !_foreground ||
        _cannotSay ||
        _asking ||
        _disposed) {
      return;
    }
    _asking = true;
    try {
      final delivery = await client.getDelivery();
      if (_client() == client) {
        _accept(delivery);
      }
    } on Object catch (e) {
      if (_client() != client) {
        return;
      }
      if (e is! PlayerException) {
        // An answer that is not a delivery: the last one stands.
        return;
      }
      if (e.code == GrpcCode.unimplemented || e.isPermissionDenied) {
        // A player from before deliveries (or the demo's): it never will.
        _cannotSay = true;
        _notify();
        _accept(null);
      } else if (e.code == GrpcCode.failedPrecondition) {
        // A player with no project to deliver to.
        _accept(null);
      } else {
        // Busy with another command, or no answer: the last one stands.
        _lostIfUnanswered(client, e);
      }
    } finally {
      _asking = false;
    }
  }

  void _notify() {
    if (!_disposed) {
      notifyListeners();
    }
  }

  @override
  void dispose() {
    _disposed = true;
    _timer?.cancel();
    _timer = null;
    super.dispose();
  }
}

/// A rig's line as the app says it: as the rig said it, but that a
/// set-aside line leaves out where the copy is on the rig's disk ("Set
/// aside: v15's Hold On, in `.mtrack/…/Hold On/`."), which the rig's own
/// surfaces show and a phone has no use for. The path is the one part of a
/// line the rig puts in backquotes.
String phoneText(player.DeliveryLine line) {
  if (line.part != 'set_aside') {
    return line.text;
  }
  return line.text.replaceFirst(RegExp(r', in `[^`]*`(?=\.$)'), '');
}

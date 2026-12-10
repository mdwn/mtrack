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
import 'package:mtrack_remote/gen/player/v1/player.pb.dart' as pp;

/// What the rig says of the version a phone takes: the time is fixed, as
/// the player's clock would say it today.
const String takenAt = '18:05';

/// A rig's deliveries as the player keeps them, and what it says of them:
/// the lines are the ones `deliver::words` writes, word for word, for the
/// states a phone sees. One song, Hold On, can be changed on the rig, and
/// the version that arrives, [next], changes Hold On and Neon.
class RigDelivery {
  /// The version the rig plays; null before its first take.
  int? plays = 14;

  /// Whether Hold On was changed on the rig since that version, from a
  /// phone called Moose's Pixel at 16:40.
  bool holdOnChanged = false;

  /// What is in the arrivals folder: version [next], whole or [have] of
  /// [total] bytes.
  bool arrived = false;
  int next = 15;
  bool whole = true;
  int have = 240000000;
  int total = 240000000;

  /// Why it stopped arriving, when it stopped part-way.
  String? stoppedCause;

  /// Why what has arrived can't be taken.
  String? refused;

  /// A take waits for the song playing to end.
  bool waits = false;

  /// The version Not now was said of at the rig (`not-now.json`), which
  /// changes none of its lines.
  int? notNow;

  /// Where the last take was made from, as the rig says it; null when
  /// nothing has been taken here.
  String? takenFrom;

  /// The version an undo goes back to, when there is one.
  int? undoTo;

  /// Whose copy of Hold On is set aside: 'arrival' after a take that kept
  /// the rig's, 'rig' after "Use v15's Hold On instead".
  String? setAside;

  static const String _unit = 'songs/Hold On';

  /// Where the rig stands, with [playing] the song playing, if one is.
  pp.Delivery toProto({String? playing}) {
    final lines = <pp.DeliveryLine>[];
    pp.DeliveryAction action(String kind, String label, {String? unit}) =>
        pp.DeliveryAction(kind: kind, label: label, unit: unit);
    pp.DeliveryLine line(
      String part,
      String text, [
      List<pp.DeliveryAction> actions = const [],
    ]) => pp.DeliveryLine(part: part, text: text, actions: actions);

    final version = plays;
    if (version != null) {
      var text = holdOnChanged
          ? 'This rig plays v$version, with Hold On as changed here from '
                "Moose's Pixel at 16:40."
          : 'This rig plays v$version.';
      final actions = <pp.DeliveryAction>[];
      if (takenFrom != null && undoTo != null) {
        text = '$text Taken at $takenAt, $takenFrom.';
        actions.add(action('undo', 'Undo the take (back to v$undoTo)'));
      }
      lines.add(line('plays', text, actions));
      if (setAside == 'arrival') {
        lines.add(
          line(
            'set_aside',
            "Set aside: v$version's Hold On, in "
                '`.mtrack/arrivals/set-aside/v$version/songs/Hold On/`.',
            [
              action(
                'use_set_aside',
                "Use v$version's Hold On instead",
                unit: _unit,
              ),
            ],
          ),
        );
      } else if (setAside == 'rig') {
        lines.add(
          line(
            'set_aside',
            "Hold On is now v$version's. The rig's Hold On is set aside.",
            [action('use_rigs', "Use the rig's Hold On again", unit: _unit)],
          ),
        );
      }
    }
    if (refused != null) {
      lines.add(line('arrival', refused!));
    }
    final stays = version == null ? 'what it has' : 'v$version';
    if (arrived) {
      if (waits) {
        lines.add(
          line(
            'arrival',
            'This rig takes v$next when ${playing ?? 'the song'} ends. It keeps '
                'playing $stays until then.',
            [action('cancel', 'Cancel')],
          ),
        );
      } else if (!whole) {
        if (refused == null) {
          lines.add(
            line(
              'arrival',
              stoppedCause == null
                  ? 'v$next is arriving from the hub: ${_mb(have)} of '
                        '${_mb(total)} MB. Nothing on this rig changes until '
                        'someone takes it.'
                  : 'v$next stopped arriving at ${_mb(have)} of ${_mb(total)} '
                        'MB: $stoppedCause. Nothing that plays was changed: '
                        'this rig still plays v$version. The ${_mb(have)} MB '
                        'fetched are kept, to carry on. Run the same pull to '
                        'carry on.',
            ),
          );
        }
      } else {
        lines.add(
          line(
            'arrival',
            'v$next has arrived. From the hub · sent Tue 17:20 by Alex · '
                'changes Hold On and Neon.',
          ),
        );
        if (holdOnChanged) {
          lines.add(
            line(
              'arrival',
              "Hold On was changed here at 16:40, from Moose's Pixel. v$next "
                  "changes Hold On too. Taking v$next keeps the rig's Hold On; "
                  "v$next's Hold On is set aside on the rig, and you can switch "
                  'to it later.',
            ),
          );
        }
        if (playing != null) {
          lines.add(
            line('arrival', '$playing is playing. A take waits until it ends.'),
          );
        }
        lines.last.actions.addAll([
          action(
            'take',
            holdOnChanged
                ? "Take v$next, keep the rig's Hold On"
                : 'Take v$next',
          ),
          action('not_now', 'Not now'),
        ]);
        lines.add(
          line(
            'arrival',
            'Nothing on this rig changes until someone takes it.',
          ),
        );
      }
    }
    return pp.Delivery(
      format: 1,
      projectDir: '/var/lib/mtrack',
      plays: version == null ? null : Int64(version),
      arrived: arrived
          ? pp.DeliveryArrived(
              version: Int64(next),
              source: 'the hub',
              whole: whole,
              haveBytes: Int64(have),
              totalBytes: Int64(total),
              changes: [_unit, 'songs/Neon'],
              stopped: stoppedCause == null
                  ? null
                  : pp.DeliveryStopped(
                      at: '2026-12-09T17:52:00Z',
                      cause: stoppedCause,
                    ),
            )
          : null,
      waitsForSong: waits,
      playing: playing,
      refused: refused,
      lines: lines,
      names: {_unit: 'Hold On', 'songs/Neon': 'Neon'}.entries,
    );
  }

  static String _mb(int bytes) => (bytes / 1000000).round().toString();

  /// Makes the take: [next] is what the rig plays, Hold On kept if it was
  /// changed here.
  void take({String from = 'from a phone'}) {
    undoTo = plays;
    plays = next;
    takenFrom = from;
    arrived = false;
    waits = false;
    notNow = null;
    setAside = holdOnChanged ? 'arrival' : null;
  }
}

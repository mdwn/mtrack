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
import 'package:material_ui/material_ui.dart';

import '../../gen/player/v1/player.pb.dart' as player;
import '../app/arrivals.dart';
import '../app/session.dart';
import 'session_scope.dart';
import 'theme.dart';
import 'widgets.dart';

/// The Show strip, on the Now tab: one line of where the rig stands with
/// its deliveries (what has arrived first, else what it plays), which
/// opens the show sheet with every line and its buttons. Not there when
/// the rig has nothing to say.
class ShowStrip extends StatelessWidget {
  const ShowStrip({super.key});

  @override
  Widget build(BuildContext context) {
    final session = SessionScope.of(context);
    final arrivals = session.arrivals;
    return ListenableBuilder(
      listenable: arrivals,
      builder: (context, _) {
        final line = arrivals.stripLine;
        if (line == null) {
          return const SizedBox.shrink();
        }
        final colors = context.colors;
        final arriving = arrivals.lines.any((l) => l.part == 'arrival');
        return Padding(
          padding: const EdgeInsets.fromLTRB(18, 8, 18, 0),
          child: RowCard(
            mark: arriving ? colors.amber : null,
            semanticLabel: 'Show: $line',
            semanticHint: 'Opens the show',
            onTap: () => showShowSheet(context),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    line,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: AppText.body.copyWith(color: colors.text),
                  ),
                ),
                const SizedBox(width: 8),
                Icon(Icons.chevron_right, color: colors.muted),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// Opens the show sheet: every line the rig says of its deliveries, with
/// the buttons under them, kept up to date while it is open.
/// What a button answered is said in the sheet it was pressed in, and
/// forgotten when it closes.
Future<void> showShowSheet(BuildContext context) async {
  final session = SessionScope.read(context);
  await showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (sheet) =>
        SessionScope(session: session, child: const _ShowSheet()),
  );
  session.arrivals.forgetSaid();
}

class _ShowSheet extends StatelessWidget {
  const _ShowSheet();

  @override
  Widget build(BuildContext context) {
    final session = SessionScope.of(context);
    final arrivals = session.arrivals;
    // The sheet's own safe area leaves the bottom alone, so the last button
    // would sit under the system's navigation bar.
    final below = MediaQuery.viewPaddingOf(context).bottom;
    return ListenableBuilder(
      listenable: arrivals,
      builder: (context, _) {
        final colors = context.colors;
        final lines = arrivals.lines;
        final said = arrivals.said;
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(18, 18, 18, 24 + below),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text('Show', style: AppText.heading.copyWith(color: colors.text)),
              const SizedBox(height: 12),
              if (lines.isEmpty && said == null)
                Text(
                  'Nothing to say about the show.',
                  style: AppText.body.copyWith(color: colors.muted),
                ),
              for (final line in lines) ...[
                Text(
                  line.text,
                  style: AppText.body.copyWith(color: colors.text),
                ),
                if (line.actions.isNotEmpty) ...[
                  const SizedBox(height: 10),
                  for (final action in line.actions) ...[
                    _ActionButton(
                      session: session,
                      arrivals: arrivals,
                      action: action,
                    ),
                    const SizedBox(height: 8),
                  ],
                ],
                const SizedBox(height: 10),
              ],
              if (said != null)
                Semantics(
                  liveRegion: true,
                  child: Text(
                    said,
                    style: AppText.body.copyWith(color: colors.muted),
                  ),
                ),
            ],
          ),
        );
      },
    );
  }
}

class _ActionButton extends StatelessWidget {
  const _ActionButton({
    required this.session,
    required this.arrivals,
    required this.action,
  });

  final Session session;
  final Arrivals arrivals;
  final player.DeliveryAction action;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final notNow = action.kind == 'not_now';
    final primary = action.kind == 'take' || action.kind == 'cancel';
    // Not now puts the arrival away even with no link to tell the rig.
    final enabled = !arrivals.busy && (notNow || session.isReady);
    return ChunkyButton(
      height: 48,
      fontSize: 16,
      label: action.label,
      semanticLabel: action.label,
      borderColor: primary ? colors.cyan : null,
      foreground: primary ? colors.cyan : null,
      onPressed: enabled
          ? () async {
              final navigator = Navigator.of(context);
              await arrivals.press(action);
              // A Not now the rig refused stays open to say why.
              if (notNow && arrivals.said == null && navigator.mounted) {
                navigator.pop();
              }
            }
          : null,
    );
  }
}

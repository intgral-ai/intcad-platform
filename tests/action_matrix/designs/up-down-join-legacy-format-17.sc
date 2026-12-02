{
  "format": "solidcraft/17",
  "name": "format17-neutral-open-shell-up-down",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 1,
      "name": "HousingBase",
      "suppressed": false,
      "body_names": [
        "Housing"
      ],
      "type": "box",
      "corner": [
        -18.0,
        -12.0,
        0.0
      ],
      "length": "36",
      "width": "24",
      "height": "14",
      "operation": "new_body"
    },
    {
      "id": 2,
      "name": "OpenShell",
      "suppressed": false,
      "type": "shell",
      "faces": [
        [
          0.0,
          0.0,
          14.0
        ]
      ],
      "thickness": "3",
      "body": "Housing",
      "direction": "inside"
    },
    {
      "id": 3,
      "name": "RemoveHousing",
      "suppressed": false,
      "type": "remove",
      "bodies": [
        "Housing"
      ]
    },
    {
      "id": 4,
      "name": "Squares",
      "suppressed": false,
      "type": "sketch",
      "plane": {
        "type": "origin",
        "name": "XY"
      },
      "sketch": {
        "constraints": [
          {
            "id": "k1",
            "l": 0,
            "type": "horizontal"
          },
          {
            "id": "k2",
            "l": 1,
            "type": "horizontal"
          },
          {
            "id": "k3",
            "l": 2,
            "type": "horizontal"
          },
          {
            "id": "k4",
            "l": 3,
            "type": "horizontal"
          },
          {
            "id": "k5",
            "l": 4,
            "type": "horizontal"
          },
          {
            "id": "k6",
            "l": 5,
            "type": "horizontal"
          },
          {
            "id": "k7",
            "l": 6,
            "type": "vertical"
          },
          {
            "id": "k8",
            "l": 7,
            "type": "vertical"
          },
          {
            "id": "k9",
            "l": 8,
            "type": "vertical"
          },
          {
            "id": "k10",
            "l": 9,
            "type": "vertical"
          },
          {
            "id": "k11",
            "l": 10,
            "type": "vertical"
          },
          {
            "id": "k12",
            "l": 11,
            "type": "vertical"
          },
          {
            "id": "k13",
            "p": 0,
            "q": 5,
            "type": "coincident"
          }
        ],
        "counters": {
          "k": 13,
          "l": 12,
          "p": 9
        },
        "curves": [
          {
            "a": 1,
            "b": 2,
            "construction": false,
            "id": "l1",
            "type": "line"
          },
          {
            "a": 2,
            "b": 3,
            "construction": false,
            "id": "l2",
            "type": "line"
          },
          {
            "a": 4,
            "b": 5,
            "construction": false,
            "id": "l3",
            "type": "line"
          },
          {
            "a": 5,
            "b": 6,
            "construction": false,
            "id": "l4",
            "type": "line"
          },
          {
            "a": 7,
            "b": 8,
            "construction": false,
            "id": "l5",
            "type": "line"
          },
          {
            "a": 8,
            "b": 9,
            "construction": false,
            "id": "l6",
            "type": "line"
          },
          {
            "a": 1,
            "b": 4,
            "construction": false,
            "id": "l7",
            "type": "line"
          },
          {
            "a": 4,
            "b": 7,
            "construction": false,
            "id": "l8",
            "type": "line"
          },
          {
            "a": 2,
            "b": 5,
            "construction": false,
            "id": "l9",
            "type": "line"
          },
          {
            "a": 5,
            "b": 8,
            "construction": false,
            "id": "l10",
            "type": "line"
          },
          {
            "a": 3,
            "b": 6,
            "construction": false,
            "id": "l11",
            "type": "line"
          },
          {
            "a": 6,
            "b": 9,
            "construction": false,
            "id": "l12",
            "type": "line"
          }
        ],
        "points": [
          {
            "fixed": true,
            "id": "origin",
            "pos": [
              0.0,
              0.0
            ]
          },
          {
            "fixed": false,
            "id": "p1",
            "pos": [
              -10.0,
              -10.0
            ]
          },
          {
            "fixed": false,
            "id": "p2",
            "pos": [
              0.0,
              -10.0
            ]
          },
          {
            "fixed": false,
            "id": "p3",
            "pos": [
              10.0,
              -10.0
            ]
          },
          {
            "fixed": false,
            "id": "p4",
            "pos": [
              -10.0,
              0.0
            ]
          },
          {
            "fixed": false,
            "id": "p5",
            "pos": [
              0.0,
              0.0
            ]
          },
          {
            "fixed": false,
            "id": "p6",
            "pos": [
              10.0,
              0.0
            ]
          },
          {
            "fixed": false,
            "id": "p7",
            "pos": [
              -10.0,
              10.0
            ]
          },
          {
            "fixed": false,
            "id": "p8",
            "pos": [
              0.0,
              10.0
            ]
          },
          {
            "fixed": false,
            "id": "p9",
            "pos": [
              10.0,
              10.0
            ]
          }
        ]
      }
    },
    {
      "id": 5,
      "name": "UpExtrude",
      "suppressed": false,
      "body_names": [
        "JoinedBody"
      ],
      "type": "extrude",
      "sketch": 4,
      "profiles": {
        "type": "points",
        "points": [
          [
            -5.0,
            5.0
          ],
          [
            -5.0,
            -5.0
          ],
          [
            5.0,
            -5.0
          ]
        ]
      },
      "extent": {
        "direction": "positive",
        "distance": "10"
      },
      "operation": "new_body"
    },
    {
      "id": 6,
      "name": "DownJoin",
      "suppressed": false,
      "type": "extrude",
      "sketch": 4,
      "profiles": {
        "type": "points",
        "points": [
          [
            5.0,
            5.0
          ],
          [
            5.0,
            -5.0
          ],
          [
            -5.0,
            5.0
          ]
        ]
      },
      "extent": {
        "direction": "negative",
        "distance": "10"
      },
      "operation": "join",
      "targets": [
        "JoinedBody"
      ]
    }
  ],
  "next_id": 7
}

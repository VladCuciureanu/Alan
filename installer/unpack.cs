// Unpacks the installers that Tauri makes with NSIS ("SetCompressor /SOLID lzma"), for check-public.ps1, so that nothing has to be installed for it.
// Written for Windows PowerShell's own C# compiler, which knows only C# 5.
using System;
using System.Collections.Generic;

public static class AlanUnpack {
    static readonly byte[] Mark = { 0xEF, 0xBE, 0xAD, 0xDE, 0x4E, 0x75, 0x6C, 0x6C, 0x73, 0x6F, 0x66, 0x74, 0x49, 0x6E, 0x73, 0x74 };

    /// Every part of the installer: its script, then each file, and the same for the uninstaller in it. Nothing if this is no installer.
    public static List<byte[]> Parts(byte[] file) {
        var parts = new List<byte[]>();
        int at = Find(file);
        if (at < 0) return parts;
        uint script = BitConverter.ToUInt32(file, at + 16);
        long all = BitConverter.ToUInt32(file, at + 20);
        int start = at + 24;
        long end = at - 4 + all;
        if (end > file.Length || end < start + 10) throw new Exception("the installer is cut off");
        if (file[start] != 0x5D || file[start + 1] != 0 || file[start + 2] != 0) throw new Exception("packed in another way than expected");
        byte[] data = new Lzma(file, start, (int)end).Run();
        int position = 0;
        while (position < data.Length) {
            if (position + 4 > data.Length) throw new Exception("a part without its length");
            uint length = BitConverter.ToUInt32(data, position);
            position += 4;
            if (length > data.Length - position) throw new Exception("a part is cut off");
            if (parts.Count == 0 && length != script) throw new Exception("the script has another length than expected");
            var part = new byte[length];
            Array.Copy(data, position, part, 0, length);
            position += (int)length;
            parts.Add(part);
        }
        foreach (var part in parts.ToArray()) parts.AddRange(Parts(part));
        return parts;
    }

    static int Find(byte[] data) {
        for (int i = 4; i + 24 <= data.Length; i++) {
            if (data[i] != Mark[0]) continue;
            int n = 1;
            while (n < Mark.Length && data[i + n] == Mark[n]) n++;
            // The program that unpacks has the mark in its code as well, but not with a number of zero to 15 before it.
            if (n == Mark.Length && BitConverter.ToUInt32(data, i - 4) < 16) return i;
        }
        return -1;
    }

    class Lzma {
        readonly byte[] input;
        readonly int end;
        int next;
        uint range = 0xFFFFFFFF, code;
        byte[] output = new byte[1 << 24];
        int size;
        readonly int lc, lp, pb;

        public Lzma(byte[] data, int start, int end) {
            input = data;
            this.end = end;
            int properties = data[start];
            lc = properties % 9; lp = properties / 9 % 5; pb = properties / 45;
            next = start + 6; // five of properties, and a first byte that is always zero
            for (int i = 0; i < 4; i++) code = code << 8 | Next();
        }

        byte Next() {
            // The coder may look at most a few bytes past the end.
            if (next >= end + 8) throw new Exception("the installer ends too early");
            byte b = next < end ? input[next] : (byte)0;
            next++;
            return b;
        }

        static ushort[] Even(int n) {
            var all = new ushort[n];
            for (int i = 0; i < n; i++) all[i] = 1024;
            return all;
        }

        int Bit(ushort[] table, int i) {
            uint bound = (range >> 11) * table[i];
            int bit;
            if (code < bound) { range = bound; table[i] += (ushort)((2048 - table[i]) >> 5); bit = 0; }
            else { range -= bound; code -= bound; table[i] -= (ushort)(table[i] >> 5); bit = 1; }
            if (range < 1 << 24) { range <<= 8; code = code << 8 | Next(); }
            return bit;
        }

        int Tree(ushort[] table, int offset, int bits) {
            int m = 1;
            for (int i = 0; i < bits; i++) m = m << 1 | Bit(table, offset + m);
            return m - (1 << bits);
        }

        int Reverse(ushort[] table, int offset, int bits) {
            int m = 1, value = 0;
            for (int i = 0; i < bits; i++) { int b = Bit(table, offset + m); m = m << 1 | b; value |= b << i; }
            return value;
        }

        class Lengths { public ushort[] Choice = Even(2), Low = Even(16 << 3), Middle = Even(16 << 3), High = Even(256); }

        int Length(Lengths l, int state) {
            if (Bit(l.Choice, 0) == 0) return Tree(l.Low, state << 3, 3);
            if (Bit(l.Choice, 1) == 0) return 8 + Tree(l.Middle, state << 3, 3);
            return 16 + Tree(l.High, 0, 8);
        }

        void Put(byte b) {
            if (size == output.Length) Array.Resize(ref output, checked(size * 2));
            output[size++] = b;
        }

        public byte[] Run() {
            ushort[] isMatch = Even(12 << 4), isRep = Even(12), isRep0 = Even(12), isRep1 = Even(12), isRep2 = Even(12), isLong = Even(12 << 4);
            ushort[] slots = Even(4 << 6), special = Even(128), align = Even(16), literal = Even(0x300 << (lc + lp));
            Lengths match = new Lengths(), rep = new Lengths();
            int state = 0, rep0 = 0, rep1 = 0, rep2 = 0, rep3 = 0;
            while (true) {
                // Without a mark at the end, the data ends where the input does.
                if (next > end + 4) break;
                int place = size & ((1 << pb) - 1);
                if (Bit(isMatch, (state << 4) + place) == 0) {
                    int before = size > 0 ? output[size - 1] : 0;
                    int offset = 0x300 * (((size & ((1 << lp) - 1)) << lc) + (before >> (8 - lc)));
                    int symbol = 1;
                    if (state >= 7) {
                        int other = output[size - rep0 - 1];
                        do {
                            int bit = other >> 7 & 1;
                            other <<= 1;
                            int got = Bit(literal, offset + ((1 + bit) << 8) + symbol);
                            symbol = symbol << 1 | got;
                            if (bit != got) break;
                        } while (symbol < 0x100);
                    }
                    while (symbol < 0x100) symbol = symbol << 1 | Bit(literal, offset + symbol);
                    Put((byte)symbol);
                    state = state < 4 ? 0 : state < 10 ? state - 3 : state - 6;
                    continue;
                }
                int length;
                if (Bit(isRep, state) == 0) {
                    rep3 = rep2; rep2 = rep1; rep1 = rep0;
                    length = Length(match, place);
                    state = state < 7 ? 7 : 10;
                    int slot = Tree(slots, Math.Min(length, 3) << 6, 6);
                    if (slot < 4) rep0 = slot;
                    else {
                        int bits = (slot >> 1) - 1;
                        uint distance = (uint)(2 | slot & 1) << bits;
                        if (slot < 14) distance += (uint)Reverse(special, (int)distance - slot, bits);
                        else {
                            uint direct = 0;
                            for (int i = 0; i < bits - 4; i++) {
                                range >>= 1;
                                uint bit = code >= range ? 1u : 0u;
                                if (bit == 1) code -= range;
                                direct = direct << 1 | bit;
                                if (range < 1 << 24) { range <<= 8; code = code << 8 | Next(); }
                            }
                            distance += direct << 4;
                            distance += (uint)Reverse(align, 0, 4);
                        }
                        if (distance == 0xFFFFFFFF) break;
                        rep0 = (int)distance;
                    }
                } else {
                    if (Bit(isRep0, state) == 0) {
                        if (Bit(isLong, (state << 4) + place) == 0) {
                            state = state < 7 ? 9 : 11;
                            Put(output[size - rep0 - 1]);
                            continue;
                        }
                    } else {
                        int distance;
                        if (Bit(isRep1, state) == 0) distance = rep1;
                        else {
                            if (Bit(isRep2, state) == 0) distance = rep2;
                            else { distance = rep3; rep3 = rep2; }
                            rep2 = rep1;
                        }
                        rep1 = rep0; rep0 = distance;
                    }
                    length = Length(rep, place);
                    state = state < 7 ? 8 : 11;
                }
                if (rep0 < 0 || rep0 >= size) throw new Exception("the installer is damaged");
                for (int i = 0; i < length + 2; i++) Put(output[size - rep0 - 1]);
            }
            Array.Resize(ref output, size);
            return output;
        }
    }
}
